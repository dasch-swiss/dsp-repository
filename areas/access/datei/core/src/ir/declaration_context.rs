//! Reading a stored TEI declaration into a label-generator context.
//!
//! A driving file's `<witness>` is stored verbatim as text
//! (`driven_column_meta.decl_json`). To let a label generator choose
//! which part of it to show, that text has to become an
//! [`EvalContext`] — the attribute views and descendant occurrences the
//! evaluator reads.
//!
//! The evaluator is pure: it takes that context and never asks where
//! the tree came from. So this reader is the whole of what makes a
//! stored declaration labellable, and nothing here is specific to
//! witnesses — any stored TEI element can be read the same way.
//!
//! Parsed with **roxmltree**, as [`super::driving_file`] parses the
//! file this text came from. Occurrences are keyed by **local name in
//! any namespace**, so a declaration writing `<tei:abbr>` is read as
//! one writing `<abbr>` — the same choice, for the same reason, that
//! `driving_file` documents for `<link>`.
//!
//! This reads an IR row, never a file. `tests/ir_no_xml_at_render.rs`
//! bans XML parsing inside the three render modules it names; this is
//! not one of them, and the row it reads is already in the database by
//! the time a render asks for it.

use std::collections::HashMap;

use roxmltree::{Document, Node};

use crate::processing::label_generator::{AttrView, EvalContext};

/// Read a stored TEI element into an evaluation context.
///
/// The element itself is the scope: its attributes and text are
/// in-scope, and every descendant is an occurrence keyed by its
/// lowercased local name, carrying its depth below that root.
///
/// `None` when the text does not parse. A declaration is written by a
/// project's own scripts and stored verbatim, so a malformed one is
/// possible in the way any stored string is — and a page that renders
/// one column badly is better than a page that does not render.
pub fn read_declaration(decl: &str) -> Option<EvalContext> {
    let doc = Document::parse(decl).ok()?;
    let root = scope_root(&doc)?;

    let mut descendants: HashMap<String, Vec<AttrView>> = HashMap::new();
    let mut descendant_text: HashMap<String, Vec<String>> = HashMap::new();
    let mut descendant_depth: HashMap<String, Vec<u32>> = HashMap::new();

    // `descendants()` yields the root first; the root is the scope, not
    // an occurrence within it.
    for node in root.descendants().skip(1).filter(Node::is_element) {
        let name = node.tag_name().name().to_ascii_lowercase();
        descendants.entry(name.clone()).or_default().push(attrs(node));
        descendant_text.entry(name.clone()).or_default().push(text_of(node));
        descendant_depth.entry(name).or_default().push(depth_below(root, node));
    }

    Some(EvalContext {
        in_scope: attrs(root),
        in_scope_element_name: Some(root.tag_name().name().to_ascii_lowercase()),
        in_scope_text: Some(text_of(root)),
        descendants,
        descendant_text,
        descendant_depth,
        counter: None,
        ancestors: HashMap::new(),
    })
}

/// The declared element itself.
///
/// A declaration whose namespaces were declared by an ancestor is
/// stored wrapped in a `<declaration>` element carrying those bindings
/// (see `driving_file::standalone_declaration`), so the element the
/// generator scopes to is that wrapper's one child.
fn scope_root<'a>(doc: &'a Document<'a>) -> Option<Node<'a, 'a>> {
    let root = doc.root_element();
    if root.tag_name().name() != "declaration" {
        return Some(root);
    }
    root.children().find(Node::is_element)
}

/// A node's attributes, by local name.
///
/// Local name, not qualified: an element is matched by local name, so
/// its attributes are read the same way. `xml:id` keeps its prefix,
/// as the rest of the IR spells it.
fn attrs(node: Node<'_, '_>) -> AttrView {
    node.attributes()
        .map(|a| {
            let key = match a.namespace() {
                Some(roxmltree::NS_XML_URI) => format!("xml:{}", a.name()),
                _ => a.name().to_string(),
            };
            (key, a.value().to_string())
        })
        .collect()
}

/// A node's text as a reader reads it: every descendant text node in
/// document order, markup dropped.
///
/// `<abbr>Ferrara <hi>1553</hi></abbr>` reads `Ferrara 1553` — the
/// nested element contributes its text and not its tags.
fn text_of(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// How many levels below `root` the node sits. The root's own child is
/// 1, which is what makes `FirstAtDepth { depth: 1 }` mean "the
/// declaration's own".
fn depth_below(root: Node<'_, '_>, node: Node<'_, '_>) -> u32 {
    let mut depth = 0;
    let mut cur = node;
    while let Some(parent) = cur.parent() {
        if parent == root {
            return depth + 1;
        }
        depth += 1;
        cur = parent;
    }
    depth
}
