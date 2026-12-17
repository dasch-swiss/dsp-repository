//! The forms a realisation does not display, and the gaps around them.
//!
//! [`not_displayed`] names the elements whose form the selected level leaves out. They stay in
//! the event stream (the DOM keeps them); [`merge_gaps`] then takes their [`RenderEvent::Space`]
//! events out of the stream as if the elements were absent, and the whitespace rules treat them
//! as absent too.
//!
//! The view's CSS hides the forms the selected level does not display, so spacing treats them as
//! absent; the rules are in `docs/src/datei/whitespace.md`, "Spacing around forms a level does
//! not display".

use std::collections::HashSet;

use unicode_general_category::{get_general_category, GeneralCategory};

use crate::ir::{NodeId, RenderEvent};
use crate::processing::realisation::{hiding, Declaration, Parent, ParentForms, SelectedLevels};
use crate::processing::whitespace::{absent_mask, partners};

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

    // The forms each open element hosts, built once when it opens.
    let mut parents: Vec<ParentForms<'_>> = Vec::new();
    let mut i = 0;
    while i < events.len() {
        match &events[i] {
            RenderEvent::Open { node_id, name, .. } => {
                if hiding(decl, selected, name, &children[i], parents.last()).is_some() {
                    hidden.insert(*node_id);
                    i = partner[i].map_or(events.len(), |end| end + 1);
                    continue;
                }
                parents.push(ParentForms::of(decl, Parent { element: name, children: &children[i] }));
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A [`RenderEvent::Space`], or a text of nothing but gap characters.
    Space,
    Print,
    Element {
        hidden: bool,
        empty: bool,
        has_hidden: bool,
    },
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

/// The whitespace load leaves in text; a no-break space is content, never a gap.
fn is_gap(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// A space event, or a text of nothing but gap characters.
fn is_blank(event: &RenderEvent) -> bool {
    match event {
        RenderEvent::Space => true,
        RenderEvent::Text { text, .. } => !text.is_empty() && text.chars().all(is_gap),
        _ => false,
    }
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
        let dead = absent_mask(events, &partner, hidden);
        let mut root = vec![false; events.len()];
        let mut until = 0;
        for (i, event) in events.iter().enumerate() {
            if let RenderEvent::Open { node_id, .. } = event {
                if i >= until && hidden.contains(node_id) {
                    root[i] = true;
                    until = partner[i].map_or(events.len(), |end| end + 1);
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
                event if is_blank(event) => (i, Kind::Space),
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

    /// The event holding the gap at one edge of `events[lo..hi]`: a space event or a text whose
    /// edge is a gap character, met before anything printed. `skip_dead` passes over hidden
    /// subtrees.
    fn edge_gap(&self, lo: usize, hi: usize, trailing: bool, skip_dead: bool) -> Option<usize> {
        // `Some(found)` ends the scan with `found`.
        let visit = |i: usize| -> Option<Option<usize>> {
            if skip_dead && self.dead[i] {
                return None;
            }
            match &self.events[i] {
                RenderEvent::Space => Some(Some(i)),
                RenderEvent::Text { text, .. } => {
                    let edge = if trailing {
                        text.chars().next_back()
                    } else {
                        text.chars().next()
                    };
                    edge.map(|c| is_gap(c).then_some(i))
                }
                event if is_print(event) => Some(None),
                _ => None,
            }
        };
        if trailing {
            for i in (lo..hi).rev() {
                if let Some(found) = visit(i) {
                    return found;
                }
            }
        } else {
            for i in lo..hi {
                if let Some(found) = visit(i) {
                    return found;
                }
            }
        }
        None
    }

    fn leading_edge(&self, item: &Item) -> bool {
        self.edge_gap(item.start + 1, item.end, false, false).is_some()
    }

    fn trailing_edge(&self, item: &Item) -> bool {
        self.edge_gap(item.start + 1, item.end, true, false).is_some()
    }

    /// The event holding the gap at the edge a run faces, when `item` is a text or a shown element.
    fn gap_holder(&self, item: Option<&Item>, trailing: bool) -> Option<usize> {
        let item = item?;
        match item.kind {
            Kind::Print => self.edge_gap(item.start, item.end + 1, trailing, true),
            Kind::Element { hidden: false, .. } => self.edge_gap(item.start + 1, item.end, trailing, true),
            _ => None,
        }
    }

    /// The gaps lying before `items[k]`: the space items just before it and, when only spaces
    /// precede it in its parent, the parent's `outer` gaps; otherwise the trailing gap of the text
    /// or shown element before them.
    fn gaps_before(&self, items: &[Item], k: usize, outer: &[(usize, bool)]) -> Vec<(usize, bool)> {
        let spaces = items[..k].iter().rev().take_while(|i| i.is_space()).count();
        let mut gaps: Vec<(usize, bool)> = items[k - spaces..k].iter().map(|i| (i.start, false)).collect();
        if spaces == k {
            gaps.extend_from_slice(outer);
        } else if let Some(i) = self.gap_holder(items.get(k - spaces - 1), true) {
            gaps.push((i, true));
        }
        gaps
    }

    /// `outer` holds the gaps lying before `events[lo..hi]`'s parent, as `(event, trailing)`: the
    /// ones a run opening the parent takes out when attaching punctuation follows it.
    fn level(&self, lo: usize, hi: usize, outer: &[(usize, bool)], edits: &mut Edits) {
        let items = self.items(lo, hi);
        let mut k = 0;
        while k < items.len() {
            if !items[k].prints_nothing() {
                if matches!(items[k].kind, Kind::Element { .. }) {
                    let before = self.gaps_before(&items, k, outer);
                    self.level(items[k].start + 1, items[k].end, &before, edits);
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
                self.merge_run(&items, k, last, outer, edits);
            }
            k = last + 1;
        }
    }

    /// The text of the item when it is a [`RenderEvent::Text`].
    fn text_of(&self, item: Option<&Item>) -> Option<&str> {
        match item.map(|i| &self.events[i.start]) {
            Some(RenderEvent::Text { text, .. }) => Some(text),
            _ => None,
        }
    }

    /// The first text printed by `item`, a text or a shown element.
    fn text_shown_from(&self, item: Option<&Item>) -> Option<&str> {
        let item = item?;
        let range = match item.kind {
            Kind::Print => item.start..item.end + 1,
            Kind::Element { hidden: false, .. } => item.start + 1..item.end,
            _ => return None,
        };
        let i = range.into_iter().find(|&i| !self.dead[i] && is_print(&self.events[i]))?;
        match &self.events[i] {
            RenderEvent::Text { text, .. } => Some(text),
            _ => None,
        }
    }

    /// One run of items that print nothing, `items[first..=last]`, with a hidden form in it.
    ///
    /// Its own gaps go. Around it, a gap is a space event or a gap character at the edge of the
    /// neighbouring text or shown element; those are replaced by at most one space (see
    /// `keeps_one_space`). A run at the start or end of its parent leaves the gap there as it is,
    /// since the parent's own neighbours decide, except that a run opening its parent before
    /// attaching punctuation takes the gap before the parent with it.
    fn merge_run(&self, items: &[Item], first: usize, last: usize, outer: &[(usize, bool)], edits: &mut Edits) {
        let (run_start, run_end) = (items[first].start, items[last].end);
        for i in run_start..=run_end {
            if is_blank(&self.events[i]) {
                edits.remove_gap(&self.events[i], i, false);
            }
        }
        if items[last + 1..].iter().all(Item::is_space) {
            return;
        }
        if items[..first].iter().all(Item::is_space) {
            let after = items[last + 1..].iter().take_while(|i| i.is_space()).count();
            if self
                .text_shown_from(items.get(last + 1 + after))
                .is_some_and(|t| t.starts_with(attaches_left))
            {
                for &(i, trailing) in outer {
                    edits.remove_gap(&self.events[i], i, trailing);
                }
            }
            return;
        }
        let before = items[..first].iter().rev().take_while(|i| i.is_space()).count();
        let after = items[last + 1..].iter().take_while(|i| i.is_space()).count();
        for item in items[first - before..first].iter().chain(&items[last + 1..last + 1 + after]) {
            edits.remove_gap(&self.events[item.start], item.start, false);
        }
        let next = items.get(last + 1 + after);
        let prev_gap = self.gap_holder(items.get(first - before - 1), true);
        let next_gap = self.gap_holder(next, false);
        if let Some(i) = prev_gap {
            edits.remove_gap(&self.events[i], i, true);
        }
        if let Some(i) = next_gap {
            edits.remove_gap(&self.events[i], i, false);
        }
        let left_out = before > 0 || prev_gap.is_some();
        let right_out = after > 0 || next_gap.is_some();
        if self.keeps_one_space(&items[first..=last], left_out, right_out, next) {
            edits.insert[run_start] = true;
        }
    }

    /// Whether one space is left where the run `run` was, given a space outside it on its
    /// `left_out` and `right_out` sides and `next`, the item after the run's gap; the cases are
    /// in `docs/src/datei/whitespace.md`, "Spacing around forms a level does not display".
    fn keeps_one_space(&self, run: &[Item], left_out: bool, right_out: bool, next: Option<&Item>) -> bool {
        let left = left_out || self.leading_edge(&run[0]);
        let right = right_out || self.trailing_edge(&run[run.len() - 1]);
        if left && right {
            true
        } else if left_out {
            let empty_form = run
                .iter()
                .any(|i| matches!(i.kind, Kind::Element { hidden: false, empty: true, has_hidden: true }));
            let attaches = self.text_of(next).is_some_and(|t| t.starts_with(attaches_left));
            !(empty_form || attaches)
        } else {
            right_out
        }
    }
}

/// Punctuation that sits against the word before it: closing punctuation and the terminal marks
/// of Latin, CJK and Arabic text. Quotes are left out: which side they close differs by language.
fn attaches_left(c: char) -> bool {
    get_general_category(c) == GeneralCategory::ClosePunctuation
        || matches!(
            c,
            ',' | '.'
                | ';'
                | ':'
                | '!'
                | '?'
                | '\u{2026}'
                | '\u{3001}'
                | '\u{3002}'
                | '\u{ff0c}'
                | '\u{ff0e}'
                | '\u{ff01}'
                | '\u{ff1f}'
                | '\u{ff1a}'
                | '\u{ff1b}'
                | '\u{60c}'
                | '\u{61b}'
                | '\u{61f}'
        )
}

/// What [`merge_gaps`] changes in the stream, by event index.
struct Edits {
    drop: Vec<bool>,
    /// A [`RenderEvent::Space`] goes in before the event.
    insert: Vec<bool>,
    /// The text event loses its leading whitespace.
    trim_lead: Vec<bool>,
    /// The text event loses its trailing whitespace.
    trim_trail: Vec<bool>,
}

impl Edits {
    /// Take the gap held by event `i` out: a space event goes, a text loses its leading (or, when
    /// `trailing`, trailing) gap characters.
    fn remove_gap(&mut self, event: &RenderEvent, i: usize, trailing: bool) {
        match event {
            RenderEvent::Space => self.drop[i] = true,
            RenderEvent::Text { .. } if trailing => self.trim_trail[i] = true,
            RenderEvent::Text { .. } => self.trim_lead[i] = true,
            _ => {}
        }
    }
}

/// `events` as if every hidden subtree were absent, as far as gaps go.
///
/// The hidden elements stay in the stream; only the gaps change: [`RenderEvent::Space`] events and
/// the whitespace at the edge of a text event, whose node id stays.
/// - Spaces inside a hidden subtree are dropped.
/// - A run of siblings that prints nothing and holds a hidden form (`<app><lem/><rdg>Y</rdg></app>`
///   with `rdg` hidden and `lem` empty, or one hidden `del`) has the gaps around it replaced by one
///   space or none, by the rule on `merge_run`.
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
    let n = events.len();
    let mut edits = Edits {
        drop: vec![false; n],
        insert: vec![false; n],
        trim_lead: vec![false; n],
        trim_trail: vec![false; n],
    };
    for (i, event) in events.iter().enumerate() {
        if scan.dead[i] && matches!(event, RenderEvent::Space) {
            edits.drop[i] = true;
        }
    }
    scan.level(0, n, &[], &mut edits);

    let mut out = Vec::with_capacity(n);
    // Where a hidden form stood between two printed things, a gap that follows a gap is redundant,
    // whichever run or parent edge it came from.
    let mut after_gap = false;
    let mut hidden_in_gap = false;
    for (i, event) in events.iter().enumerate() {
        if scan.dead[i] {
            hidden_in_gap = true;
        }
        if edits.insert[i] {
            out.push(RenderEvent::Space);
            after_gap = true;
        }
        if edits.drop[i] {
            continue;
        }
        match event {
            RenderEvent::Space if scan.dead[i] => out.push(RenderEvent::Space),
            RenderEvent::Space => {
                if after_gap && hidden_in_gap {
                    continue;
                }
                after_gap = true;
                out.push(RenderEvent::Space);
            }
            RenderEvent::Text { node_id, text } if !scan.dead[i] => {
                let mut text: &str = text;
                if edits.trim_lead[i] || (after_gap && hidden_in_gap) {
                    text = text.trim_start_matches(is_gap);
                }
                if edits.trim_trail[i] {
                    text = text.trim_end_matches(is_gap);
                }
                if let Some(last) = text.chars().next_back() {
                    after_gap = is_gap(last);
                    if !text.chars().all(is_gap) {
                        hidden_in_gap = false;
                    }
                }
                out.push(RenderEvent::Text { node_id: *node_id, text: text.into() });
            }
            _ => {
                if !scan.dead[i] && is_print(event) {
                    after_gap = false;
                    hidden_in_gap = false;
                }
                out.push(event.clone());
            }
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
    /// from 1 in the order they open, texts from 100.
    fn events(src: &str) -> Vec<RenderEvent> {
        let mut out = Vec::new();
        let mut next_id = 1;
        let mut text_id = 100;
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
                out.push(RenderEvent::Text { node_id: NodeId(text_id), text: rest[..end].into() });
                text_id += 1;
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
        let stream = events(APP_SRC);
        assert_eq!(merge_gaps(&stream, &HashSet::new()), stream);
    }

    #[test]
    fn test_merge_gaps_app_at_rdg_shows_the_reading() {
        assert_eq!(shown(APP_SRC, &[APP], &[("r0", "rdg")]), "X Y,");
    }

    #[test]
    fn test_merge_gaps_deletion_between_spaces_leaves_one_space_at_none() {
        assert_eq!(shown("X~<del>doch</del>~Y", &[DEL], &[("r0", "none")]), "X Y");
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
    fn test_merge_gaps_text_space_before_empty_form_drops_the_space_before_the_comma() {
        assert_eq!(shown("X <app><lem/><rdg>Y</rdg></app>,", &[APP], &[("r0", "lem")]), "X,");
        assert_eq!(shown("X <app><lem/><rdg>Y</rdg></app>,", &[APP], &[]), "X Y,");
    }

    #[test]
    fn test_merge_gaps_text_spaces_on_both_sides_of_a_deletion_leave_one() {
        assert_eq!(shown("X <del>doch</del> Y", &[DEL], &[("r0", "none")]), "X Y");
        assert_eq!(shown("X~<del>doch</del> Y", &[DEL], &[("r0", "none")]), "X Y");
        assert_eq!(shown("X <del>doch</del>~Y", &[DEL], &[("r0", "none")]), "X Y");
    }

    #[test]
    fn test_merge_gaps_text_space_on_one_outer_side_of_a_deletion_stays() {
        assert_eq!(shown("X <del>doch</del>Y", &[DEL], &[("r0", "none")]), "X Y");
        assert_eq!(shown("X<del>doch</del> Y", &[DEL], &[("r0", "none")]), "X Y");
        assert_eq!(shown("X <del>doch</del>,", &[DEL], &[("r0", "none")]), "X,");
    }

    #[test]
    fn test_merge_gaps_space_only_inside_a_deletion_goes() {
        assert_eq!(shown("X<del>doch </del>Y", &[DEL], &[("r0", "none")]), "XY");
        assert_eq!(shown("X<del> doch</del>Y", &[DEL], &[("r0", "none")]), "XY");
    }

    #[test]
    fn test_merge_gaps_text_node_ids_stay_and_only_the_edge_whitespace_goes() {
        let decl = declaration(&[DEL]);
        let stream = events("X <del>doch</del> Y");
        let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "none")]));
        let merged = merge_gaps(&stream, &hidden);
        let texts: Vec<&str> = merged
            .iter()
            .filter_map(|e| match e {
                RenderEvent::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["X", "doch", "Y"]);
        let ids: Vec<NodeId> = merged
            .iter()
            .filter_map(|e| match e {
                RenderEvent::Text { node_id, .. } => Some(*node_id),
                _ => None,
            })
            .collect();
        assert_eq!(ids, [NodeId(100), NodeId(101), NodeId(102)]);
    }

    #[test]
    fn test_merge_gaps_deletion_before_a_quote_keeps_the_space_before_it() {
        assert_eq!(
            shown("X <del>d</del> \u{bb}Wort\u{ab}", &[DEL], &[("r0", "none")]),
            "X \u{bb}Wort\u{ab}"
        );
        assert_eq!(
            shown("X~<del>d</del>\u{bb}Wort\u{ab}", &[DEL], &[("r0", "none")]),
            "X \u{bb}Wort\u{ab}"
        );
    }

    #[test]
    fn test_merge_gaps_no_break_space_is_content_not_a_gap() {
        for nbsp in ['\u{a0}', '\u{202f}', '\u{2007}'] {
            let src = format!("X{nbsp}<del>d</del>{nbsp}Y");
            let decl = declaration(&[DEL]);
            let stream = events(&src);
            let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "none")]));
            assert_eq!(merge_gaps(&stream, &hidden), stream, "{nbsp:?}");
        }
    }

    #[test]
    fn test_merge_gaps_run_at_the_start_of_a_parent_after_a_space_leaves_one() {
        assert_eq!(shown("X~<hi><del>d</del>~Y</hi>", &[DEL], &[("r0", "none")]), "X Y");
        let decl = declaration(&[DEL]);
        let stream = events("X~<hi><del>d</del>~Y</hi>");
        let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "none")]));
        let spaces = merge_gaps(&stream, &hidden)
            .iter()
            .filter(|e| matches!(e, RenderEvent::Space))
            .count();
        assert_eq!(spaces, 1);
    }

    #[test]
    fn test_merge_gaps_run_opening_a_parent_before_attaching_punctuation_drops_the_gap_before_the_parent() {
        for (src, want) in [
            ("<w>Ranges</w>~<w><del>11</del>.</w>", "Ranges."),
            ("<w>Wohl</w>~<w><del>u</del><add>,</add></w>", "Wohl,"),
            ("<w>heut</w>~<w><del>niedertritt</del>,</w>", "heut,"),
            ("<w>heut</w> <w><del>niedertritt</del>,</w>", "heut,"),
            ("X~<w><hi><del>d</del>.</hi></w>", "X."),
        ] {
            assert_eq!(shown(src, &[DEL], &[("r0", "none")]), want, "{src}");
        }
    }

    #[test]
    fn test_merge_gaps_run_opening_a_parent_before_other_text_keeps_the_space() {
        for (src, want) in [
            ("<w>a</w>~<w><del>x</del>b</w>", "a b"),
            ("<w>a</w>~<w><del>x</del>\u{bb}b</w>", "a \u{bb}b"),
        ] {
            assert_eq!(shown(src, &[DEL], &[("r0", "none")]), want, "{src}");
        }
    }

    #[test]
    fn test_merge_gaps_visible_form_opening_a_parent_before_punctuation_keeps_the_space() {
        assert_eq!(shown("<w>a</w>~<w><del>x</del>.</w>", &[DEL], &[]), "a x.");
    }

    #[test]
    fn test_merge_gaps_run_at_the_end_of_a_parent_before_a_space_leaves_one() {
        let decl = declaration(&[DEL]);
        let stream = events("<hi>X~<del>d</del></hi>~Y");
        let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "none")]));
        let merged = merge_gaps(&stream, &hidden);
        assert_eq!(merged.iter().filter(|e| matches!(e, RenderEvent::Space)).count(), 1);
    }

    #[test]
    fn test_merge_gaps_trailing_space_in_the_left_neighbour_element_is_the_left_gap() {
        let decl = declaration(&[DEL]);
        let stream = events("<hi>X </hi><del>d</del>~Y");
        let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "none")]));
        let merged = merge_gaps(&stream, &hidden);
        assert_eq!(raw_with_marker(&merged, &hidden), "X \u{1}Y");
        assert_eq!(shown("<hi>X </hi><del>d</del>~Y", &[DEL], &[("r0", "none")]), "X Y");
    }

    #[test]
    fn test_merge_gaps_whitespace_text_between_hidden_runs_joins_them() {
        for src in [
            "X<del>a</del> <del>b</del>Y",
            "X <del>a</del> <del>b</del> Y",
            "X~<del>a</del> <del>b</del>~Y",
        ] {
            let decl = declaration(&[DEL]);
            let stream = events(src);
            let hidden = not_displayed(&stream, &decl, &selected(&decl, &[("r0", "none")]));
            let raw = raw_with_marker(&merge_gaps(&stream, &hidden), &hidden);
            let at = raw.find('\u{1}').unwrap();
            let gap = raw[..at].chars().rev().take_while(|c| c.is_whitespace()).count()
                + raw[at + 1..].chars().take_while(|c| c.is_whitespace()).count();
            assert!(gap <= 1, "{src:?} -> {raw:?}");
        }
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
    enum Piece {
        Word(String),
        Space,
        /// A text of one space.
        Blank,
        /// A word with a space on each side, inside the same text.
        Padded(String),
        Hi(String),
    }

    fn piece() -> impl Strategy<Value = Piece> {
        prop_oneof![
            "[a-z]{1,3}".prop_map(Piece::Word),
            Just(Piece::Space),
            Just(Piece::Blank),
            "[a-z]{1,3}".prop_map(Piece::Padded),
            "[a-z]{1,3}".prop_map(Piece::Hi),
        ]
    }

    fn render(items: &[Piece]) -> String {
        items
            .iter()
            .map(|i| match i {
                Piece::Word(w) => w.clone(),
                Piece::Space => "~".to_string(),
                Piece::Blank => " ".to_string(),
                Piece::Padded(w) => format!(" {w} "),
                Piece::Hi(w) => format!("<hi>{w}</hi>"),
            })
            .collect()
    }

    fn is_gap(c: char) -> bool {
        c == '~' || c == ' '
    }

    proptest! {
        /// The visible text with one `del` hidden equals that of the source with the `del` cut out
        /// and the gap where it stood collapsed to one space. The reference applies the rule's one
        /// exception to that cut: spaces at both inner edges of the `del` and none outside it leave
        /// one space, where cutting would glue the words. A `del` at the start or end of its
        /// parent keeps the outer gaps as they are.
        #[test]
        fn test_merge_gaps_visible_text_equals_the_stream_with_the_element_removed(
            before in prop::collection::vec(piece(), 0..6),
            after in prop::collection::vec(piece(), 0..6),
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

            let at_start = before.iter().all(|i| matches!(i, Piece::Space | Piece::Blank));
            let at_end = after.iter().all(|i| matches!(i, Piece::Space | Piece::Blank));
            let (left, right) = (render(&before), render(&after));
            let reference = if at_start || at_end {
                format!("{left}{right}")
            } else {
                let outer = left.ends_with(is_gap) || right.starts_with(is_gap);
                let gap = if outer || (lead && trail) { "~" } else { "" };
                format!("{}{gap}{}", left.trim_end_matches(is_gap), right.trim_start_matches(is_gap))
            };
            let expected = events_to_text(&apply_whitespace_rules(
                events(&reference),
                &rules,
                &HashMap::new(),
                &HashSet::new(),
            ));
            prop_assert_eq!(actual, expected);
        }
    }

    #[test]
    fn test_attaches_left_closing_final_and_terminal_marks_attach() {
        for c in [')', ']', '\u{3009}', ',', '.', ';', ':', '!', '?', '\u{2026}'] {
            assert!(attaches_left(c), "{c:?}");
        }
        for c in [
            '\u{3001}', '\u{3002}', '\u{ff0c}', '\u{ff0e}', '\u{ff01}', '\u{ff1f}', '\u{ff1a}', '\u{ff1b}',
        ] {
            assert!(attaches_left(c), "{c:?}");
        }
        for c in ['\u{60c}', '\u{61b}', '\u{61f}'] {
            assert!(attaches_left(c), "{c:?}");
        }
    }

    #[test]
    fn test_attaches_left_words_and_opening_punctuation_do_not_attach() {
        for c in ['a', '1', '(', '[', '\u{ab}', '\u{bb}', '\u{201c}', '\u{201d}', '-', '&'] {
            assert!(!attaches_left(c), "{c:?}");
        }
    }

    /// The live text of `events` with `\u{1}` where the first hidden subtree stood.
    fn raw_with_marker(events: &[RenderEvent], hidden: &HashSet<NodeId>) -> String {
        let partner = partners(events);
        let mut out = String::new();
        let mut marked = false;
        let mut i = 0;
        while i < events.len() {
            match &events[i] {
                RenderEvent::Open { node_id, .. } if hidden.contains(node_id) => {
                    if !marked {
                        out.push('\u{1}');
                        marked = true;
                    }
                    i = partner[i].map_or(events.len(), |end| end + 1);
                    continue;
                }
                RenderEvent::Space => out.push(' '),
                RenderEvent::Text { text, .. } => out.push_str(text),
                _ => {}
            }
            i += 1;
        }
        out
    }

    fn has_word(pieces: &[Piece]) -> bool {
        pieces.iter().any(|p| !matches!(p, Piece::Space | Piece::Blank))
    }

    proptest! {
        /// An `app` run (empty `lem`, hidden `rdg`), a hidden `del` inside a shown `hi`, at the
        /// start of one, or two hidden runs apart by a whitespace text, with words on both sides
        /// leaves at most one whitespace character where it stood.
        #[test]
        fn test_merge_gaps_run_between_words_leaves_at_most_one_space(
            before in prop::collection::vec(piece(), 1..5),
            after in prop::collection::vec(piece(), 1..5),
            shape in 0..4usize,
        ) {
            prop_assume!(has_word(&before) && has_word(&after));
            let run = "<app><lem/><rdg>Y</rdg></app>";
            let (left, right) = (render(&before), render(&after));
            let src = match shape {
                0 => format!("{left}{run}{right}"),
                1 => format!("<hi>{left}<del>x</del>{right}</hi>"),
                2 => format!("{left}<hi><del>x</del>{right}</hi>"),
                _ => format!("{left}<del>x</del> <del>y</del>{right}"),
            };
            let stream = events(&src);
            let hidden: HashSet<NodeId> = stream
                .iter()
                .filter_map(|e| match e {
                    RenderEvent::Open { node_id, name, .. } if name == "rdg" || name == "del" => Some(*node_id),
                    _ => None,
                })
                .collect();
            let raw = raw_with_marker(&merge_gaps(&stream, &hidden), &hidden);
            let at = raw.find('\u{1}').unwrap();
            let gap = raw[..at].chars().rev().take_while(|c| c.is_whitespace()).count()
                + raw[at + 1..].chars().take_while(|c| c.is_whitespace()).count();
            // A run at the start of its parent leaves a gap the source already doubles on one side.
            let outer = left.replace('~', " ").chars().rev().take_while(|c| c.is_whitespace()).count();
            let inner = right.replace('~', " ").chars().take_while(|c| c.is_whitespace()).count();
            let allowed = if shape == 2 { outer.max(inner).max(1) } else { 1 };
            prop_assert!(gap <= allowed, "{src:?} -> {raw:?}");
        }
    }

    #[test]
    fn test_not_displayed_unclosed_elements_and_stray_close_do_not_panic() {
        let decl = declaration(&[APP, DEL]);
        let sel = selected(&decl, &[("r0", "lem"), ("r1", "none")]);
        for src in [
            "<app><lem>a",
            "<app><rdg>a</rdg>",
            "<app><lem>a</lem><rdg>b",
            "</app>a</lem>",
            "<p></app><app><lem>a</lem><rdg>b</rdg></p>",
            "<del>x",
            "</del></del>",
        ] {
            let stream = events(src);
            let hidden = not_displayed(&stream, &decl, &sel);
            let merged = merge_gaps(&stream, &hidden);
            assert!(merged.len() <= stream.len() + 1, "{src}");
        }
    }

    #[test]
    fn test_not_displayed_truncated_stream_hides_the_unclosed_form_to_the_end() {
        let decl = declaration(&[APP]);
        let sel = selected(&decl, &[("r0", "lem")]);
        let stream = events("<app><lem>a</lem><rdg>b");
        let hidden = not_displayed(&stream, &decl, &sel);
        assert_eq!(hidden, HashSet::from([NodeId(3)]));
        let merged = merge_gaps(&stream, &hidden);
        assert_eq!(merged.len(), stream.len());
    }
}
