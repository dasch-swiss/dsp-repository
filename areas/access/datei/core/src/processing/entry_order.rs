//! The entries of a footnote slot's cell: numbered ones by number, then the
//! unnumbered ones that render in source order, each in its own reopened
//! ancestor chain.

use std::collections::{HashMap, HashSet};

use crate::ir::types::{NodeId, RenderEvent, UnreachedEntries};
use crate::processing::whitespace::partners;

/// How the references of the rendered unit reach an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// A reference's deciding row kept the pair to it.
    Active,
    /// Only pairs no deciding row kept lead to it.
    Inactive,
}

/// One entry: its events `start..=end` and the `Open`s open at `start`,
/// outermost first.
struct Block {
    start: usize,
    end: usize,
    chain: Vec<usize>,
    node: NodeId,
    number: Option<usize>,
}

/// The entries of a footnote cell. An entry is a `matched` element with no
/// matched element open around it, with its whole subtree. Output: every
/// numbered entry in number order, then in source order every unnumbered
/// entry that renders. An entry is `Active` (its reference kept the pair:
/// it renders), `Inactive` (reached only through dropped pairs: it never
/// renders) or absent from `reach` (no reference reaches it: it renders
/// with `Show` only). Each entry sits in its own reopened ancestor chain,
/// closed by a `Close` made from each chain `Open`. Events outside entries are
/// not emitted. A cell with no entries is returned unchanged.
pub fn order_entries(
    events: Vec<RenderEvent>,
    matched: &HashSet<NodeId>,
    entry_numbers: &HashMap<NodeId, usize>,
    reach: &HashMap<NodeId, Reach>,
    unreached: UnreachedEntries,
) -> Vec<RenderEvent> {
    let partner = partners(&events);
    let mut blocks: Vec<Block> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < events.len() {
        match &events[i] {
            RenderEvent::Open { node_id, .. } => match partner[i] {
                Some(end) if matched.contains(node_id) => {
                    blocks.push(Block {
                        start: i,
                        end,
                        chain: open.clone(),
                        node: *node_id,
                        number: entry_numbers.get(node_id).copied(),
                    });
                    i = end;
                }
                _ => open.push(i),
            },
            RenderEvent::Close { .. } => {
                open.pop();
            }
            _ => {}
        }
        i += 1;
    }
    if blocks.is_empty() {
        return events;
    }

    let mut ordered: Vec<&Block> = blocks.iter().filter(|b| b.number.is_some()).collect();
    ordered.sort_by_key(|b| b.number);
    ordered.extend(blocks.iter().filter(|b| {
        b.number.is_none()
            && match reach.get(&b.node) {
                Some(Reach::Active) => true,
                Some(Reach::Inactive) => false,
                None => unreached == UnreachedEntries::Show,
            }
    }));

    let mut out = Vec::new();
    for block in ordered {
        out.extend(block.chain.iter().map(|&c| events[c].clone()));
        out.extend_from_slice(&events[block.start..=block.end]);
        for &c in block.chain.iter().rev() {
            if let RenderEvent::Open { name, namespace, .. } = &events[c] {
                out.push(RenderEvent::Close { name: name.clone(), namespace: namespace.clone() });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(name: &str, id: i64) -> RenderEvent {
        RenderEvent::Open {
            node_id: NodeId(id),
            name: name.to_string(),
            namespace: None,
            xml_id: None,
            durable_id: None,
            datei_attrs: vec![],
            attrs: Vec::new(),
        }
    }

    fn close(name: &str) -> RenderEvent {
        RenderEvent::Close { name: name.to_string(), namespace: None }
    }

    fn text(id: i64, t: &str) -> RenderEvent {
        RenderEvent::Text { node_id: NodeId(id), text: t.to_string() }
    }

    /// Opens, closes and text as a compact string: `<name#id>`, `</name>`, `t`.
    fn show(events: &[RenderEvent]) -> String {
        events
            .iter()
            .map(|e| match e {
                RenderEvent::Open { name, node_id, .. } => format!("<{name}#{}>", node_id.0),
                RenderEvent::Close { name, .. } => format!("</{name}>"),
                RenderEvent::Text { text, .. } => text.clone(),
                RenderEvent::Space => "\u{2420}".to_string(),
                _ => String::new(),
            })
            .collect()
    }

    fn set(ids: &[i64]) -> HashSet<NodeId> {
        ids.iter().map(|&i| NodeId(i)).collect()
    }

    fn numbers(pairs: &[(i64, usize)]) -> HashMap<NodeId, usize> {
        pairs.iter().map(|&(i, n)| (NodeId(i), n)).collect()
    }

    /// Two containers, entries 3 and 2 in the first, 1 in the second.
    fn two_containers() -> Vec<RenderEvent> {
        vec![
            open("div", 1),
            open("note", 10),
            text(10, "a"),
            close("note"),
            open("note", 11),
            text(11, "b"),
            close("note"),
            close("div"),
            open("div", 2),
            open("note", 12),
            text(12, "c"),
            close("note"),
            close("div"),
        ]
    }

    #[test]
    fn numbered_entries_come_in_number_order_across_containers() {
        let out = order_entries(
            two_containers(),
            &set(&[10, 11, 12]),
            &numbers(&[(10, 3), (11, 2), (12, 1)]),
            &HashMap::new(),
            UnreachedEntries::Show,
        );
        assert_eq!(
            show(&out),
            "<div#2><note#12>c</note></div>\
             <div#1><note#11>b</note></div>\
             <div#1><note#10>a</note></div>"
        );
    }

    #[test]
    fn each_entry_reopens_its_ancestor_chain() {
        let events = vec![
            open("div", 1),
            open("list", 2),
            open("note", 10),
            close("note"),
            close("list"),
            close("div"),
        ];
        let out = order_entries(
            events,
            &set(&[10]),
            &numbers(&[(10, 1)]),
            &HashMap::new(),
            UnreachedEntries::Hide,
        );
        assert_eq!(show(&out), "<div#1><list#2><note#10></note></list></div>");
    }

    #[test]
    fn show_keeps_entries_no_reference_reaches_in_source_order_after_numbered() {
        let out = order_entries(
            two_containers(),
            &set(&[10, 11, 12]),
            &numbers(&[(11, 1)]),
            &HashMap::new(),
            UnreachedEntries::Show,
        );
        assert_eq!(
            show(&out),
            "<div#1><note#11>b</note></div>\
             <div#1><note#10>a</note></div>\
             <div#2><note#12>c</note></div>"
        );
    }

    #[test]
    fn hide_drops_entries_no_reference_reaches() {
        let out = order_entries(
            two_containers(),
            &set(&[10, 11, 12]),
            &numbers(&[(11, 1)]),
            &HashMap::new(),
            UnreachedEntries::Hide,
        );
        assert_eq!(show(&out), "<div#1><note#11>b</note></div>");
    }

    #[test]
    fn unnumbered_entries_with_show_come_in_source_order_each_in_its_chain() {
        let out = order_entries(
            two_containers(),
            &set(&[10, 11, 12]),
            &HashMap::new(),
            &HashMap::new(),
            UnreachedEntries::Show,
        );
        assert_eq!(
            show(&out),
            "<div#1><note#10>a</note></div>\
             <div#1><note#11>b</note></div>\
             <div#2><note#12>c</note></div>"
        );
    }

    #[test]
    fn hide_with_no_numbered_entries_renders_nothing() {
        let out = order_entries(
            two_containers(),
            &set(&[10, 11, 12]),
            &HashMap::new(),
            &HashMap::new(),
            UnreachedEntries::Hide,
        );
        assert_eq!(show(&out), "");
    }

    #[test]
    fn an_unpaired_ancestor_open_is_closed_after_each_entry() {
        let events = vec![
            open("div", 1),
            open("note", 10),
            text(10, "a"),
            close("note"),
            open("note", 11),
            text(11, "b"),
            close("note"),
        ];
        let out = order_entries(
            events,
            &set(&[10, 11]),
            &numbers(&[(10, 2), (11, 1)]),
            &HashMap::new(),
            UnreachedEntries::Hide,
        );
        assert_eq!(show(&out), "<div#1><note#11>b</note></div><div#1><note#10>a</note></div>");
    }

    #[test]
    fn a_matched_element_inside_an_entry_stays_in_its_outer_entry() {
        let events = vec![
            open("div", 1),
            open("note", 10),
            open("note", 11),
            text(11, "in"),
            close("note"),
            text(10, "out"),
            close("note"),
            close("div"),
        ];
        let out = order_entries(
            events,
            &set(&[10, 11]),
            &numbers(&[(10, 1), (11, 2)]),
            &HashMap::new(),
            UnreachedEntries::Show,
        );
        assert_eq!(show(&out), "<div#1><note#10><note#11>in</note>out</note></div>");
    }

    fn reach(pairs: &[(i64, Reach)]) -> HashMap<NodeId, Reach> {
        pairs.iter().map(|&(i, r)| (NodeId(i), r)).collect()
    }

    #[test]
    fn reached_unnumbered_entries_follow_the_numbered_ones_under_hide() {
        let out = order_entries(
            two_containers(),
            &set(&[10, 11, 12]),
            &numbers(&[(12, 1)]),
            &reach(&[(12, Reach::Active), (10, Reach::Active)]),
            UnreachedEntries::Hide,
        );
        assert_eq!(show(&out), "<div#2><note#12>c</note></div><div#1><note#10>a</note></div>");
    }

    #[test]
    fn show_lists_the_entries_no_reference_reaches_but_not_the_inactive_ones() {
        let out = order_entries(
            two_containers(),
            &set(&[10, 11, 12]),
            &HashMap::new(),
            &reach(&[(10, Reach::Inactive), (12, Reach::Active)]),
            UnreachedEntries::Show,
        );
        assert_eq!(show(&out), "<div#1><note#11>b</note></div><div#2><note#12>c</note></div>");
    }
}
