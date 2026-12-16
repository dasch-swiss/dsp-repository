//! IR-backed HTML emitter (`render_to_html`).
//!
//! Consumes a stream of `crate::ir::RenderEvent`s and emits the
//! `tei-{name} data-{attr}` HTML contract documented in
//! `docs/src/datei/architecture.md` (*Understand the DOM*):
//!
//! - Every TEI element becomes `<tei-{name}>` regardless of behaviour.
//! - Every attribute becomes `data-{name}="…"` (HTML-escaped).
//! - `xml:id` becomes `data-xml-id="…"` using the suffixed value stored in `nodes.xml_id`
//!   (collisions get `__dup2`, `__dup3`, …).
//! - Text is HTML-escaped and emitted verbatim — whitespace is preserved exactly as parsed.
//! - Foreign-NS elements (`RenderEvent::Open { namespace: Some(uri), .. }`) become `<tei-x-{name}
//!   data-ns="{uri}" …>` so they cannot collide with a TEI element of the same local name. The
//!   closing tag uses the same `tei-x-` prefix.
//!
//! This emitter is intentionally minimal: it does NOT evaluate ODD
//! predicates or apply behaviour-driven rendering.
//!
//! No XML parsing happens here. The only inputs are the `RenderEvent`
//! enum and `String` text values pulled from `nodes.text_value`.

use std::collections::{HashMap, HashSet};

use crate::config::LinkAt;
use crate::ir::types::NodeId;
use crate::ir::RenderEvent;
use crate::prefix::{
    ATTR_NAMESPACE, BEHAVIOUR_PREFIX, FOREIGN_PREFIX, LABEL_CLASS, LEVEL_PREFIX, LINK_BACK_CLASS, LINK_CONTENT_CLASS,
    LINK_ENTITY_CLASS, LINK_EXTERNAL_CLASS, LINK_MARKER_TAG, LINK_NUMBER_CLASS, LINK_POPOVER_CLASS, LINK_SIGN_CLASS,
    LINK_TRIGGER_CLASS, SEARCH_HIT_APPROXIMATE_CLASS, SEARCH_HIT_CLASS, TEI_PREFIX,
};
use crate::processing::link_text::{LinkHost, LinkText};
use crate::processing::references::CompiledSign;

/// A marked part of a text node's text: Unicode scalar values
/// `start..end`, drawn as `<mark class="datei-search-hit">`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkSegment {
    pub start: usize,
    pub end: usize,
    /// The marked occurrence's id; it becomes the mark's `id` where the
    /// page has not emitted it yet, so on the first segment drawn.
    pub id: String,
    pub approximate: bool,
    /// The segment belongs to the requested occurrence: with its `id`, the
    /// mark is focusable (`tabindex="-1"`) and autofocused.
    pub requested: bool,
}

/// The marked segments of each text node, ascending and disjoint, within
/// its text.
pub type MarkMap = HashMap<NodeId, Vec<MarkSegment>>;

/// Render a slice of `RenderEvent`s to an HTML string.
///
/// This is a pure function: no I/O, no DB access. Call it after
/// `render_unit_range(...)` (a unit's events; `render_range` is the same
/// walk with no reopened chain) and `IrDb::fetch_marker_classes_bulk(...)`
/// to materialise the chunk with its `datei-no-{attr}` marker classes.
///
/// `markers` maps `NodeId → Vec<String>` of marker class names stamped
/// on the node at load time (`node_marker_classes`). Pass an empty
/// `HashMap` when the renderer has no markers to emit (covered by call
/// sites that don't go through the conflict-aware pipeline).
///
/// Marker classes in the rendered `class="…"` attribute are sorted
/// **alphabetically** and joined with single spaces. The sort makes
/// render output independent of storage order in
/// `node_marker_classes` (which is not insertion-stable across the
/// `IN (…)` chunks used by `fetch_marker_classes_bulk`).
pub fn render_events_to_html(events: &[RenderEvent], markers: &HashMap<NodeId, Vec<String>>) -> String {
    let mut emitted_ids = HashSet::new();
    render_events_to_html_dedup(events, markers, None, None, None, None, &mut emitted_ids)
}

/// Render events to HTML, taking the `id`-uniqueness set from the caller.
///
/// `extra_markers_by_node` holds markers for **one** slot's cell render,
/// concatenated with the load markers before the alphabetical sort +
/// projection pass, so each grid cell carries its own `datei-slot-{token}`
/// classes. Zero-cost when `None`. `datei-slot-*` markers arrive as plain
/// classes because that prefix is not projected.
///
/// An HTML `id` must be unique per **page**, but a grid page is assembled
/// from one call per cell, and a `dom_equivalent` slot reopens the whole
/// ancestor chain inside each cell — so the same node is opened in several
/// calls. Threading the set lets the page-level caller keep `id` on the
/// first render only. Callers rendering a whole page in one call use
/// [`render_events_to_html`], which owns a fresh set. A mark's `id`
/// shares the set.
///
/// `marks` splits the text of the nodes it holds at their segments.
///
/// `links` wraps the content of the elements it holds in their entity
/// link: `<tei-x …><a class="datei-link-entity" href="…">…</a></tei-x>`. An
/// element inside a link renders no link of its own. A reference link is the
/// same wrap (`datei-link-content`), or its number as a
/// `datei-link-number` link right after the open tag or right before the
/// close tag; inside a link the number is plain text. A content or sign
/// link out of the edition adds `datei-link-external`, and a web address opens in
/// a new tab. A reference with several destinations wraps its content in a
/// `datei-link-trigger` button opening the `datei-link-popover` that follows
/// it, one link per destination; the popover's id is the first
/// `datei-link-popover-{n}` not in `emitted_ids`. Inside a link the content
/// is plain and no popover is written. A reference with a sign leaves its
/// content unwrapped and writes the sign's text, rendered from the reference
/// and not written when it reads empty, at its edge, right after
/// the open tag or right before the close tag: a `datei-link-sign` link to
/// its one destination, or the `datei-link-trigger datei-link-sign` button
/// opening the popover of several; inside a link the sign is its text
/// alone. The numbers and links are serialiser output, never text, so marks
/// do not touch them.
///
/// `entries` decorates each entry it holds, in every rendering of that
/// element, with serialiser output, never text: its number as
/// `<datei-link-marker>n</datei-link-marker>` right after the open
/// tag, and its back-link at its edge (see [`EntryDecorations`]), its text
/// and label rendered from the entry and its number: a
/// `datei-link-back` link to its one referring element, or the
/// `datei-link-trigger datei-link-back` button opening the popover of
/// several; inside a link no back-link is written.
pub fn render_events_to_html_dedup(
    events: &[RenderEvent],
    markers: &HashMap<NodeId, Vec<String>>,
    extra_markers_by_node: Option<&HashMap<NodeId, Vec<String>>>,
    marks: Option<&MarkMap>,
    links: Option<&ElementLinkMap>,
    entries: Option<EntryDecorations<'_>>,
    emitted_ids: &mut HashSet<String>,
) -> String {
    let mut out = String::new();
    // Per open element, what its `Close` emits; `Close` names no node.
    let mut on_close: Vec<OnClose> = Vec::new();
    let mut link_depth = 0_usize;
    for ev in events {
        match ev {
            RenderEvent::Open {
                node_id,
                name,
                namespace,
                xml_id,
                durable_id,
                attrs,
                datei_attrs,
            } => {
                out.push('<');
                push_tag_name(&mut out, namespace, name);
                // First occurrence only — an HTML `id` is unique per page.
                if let Some(did) = durable_id {
                    if emitted_ids.insert(did.clone()) {
                        out.push_str(" id=\"");
                        out.push_str(&attr_escape(did));
                        out.push('"');
                    }
                }
                if let Some(uri) = namespace {
                    out.push_str(" data-ns=\"");
                    out.push_str(&attr_escape(uri));
                    out.push('"');
                }
                if let Some(xid) = xml_id {
                    out.push_str(" data-xml-id=\"");
                    out.push_str(&attr_escape(xid));
                    out.push('"');
                }
                // Marker classes: alphabetically sorted,
                // space-separated, no leading/trailing whitespace.
                // Absent and empty are equivalent.
                //
                // Marker prefixes carrying source-model metadata are
                // NOT emitted as classes — they are projected into
                // `data-…` attributes instead:
                //   datei-behaviour-{name} → data-behaviour="{name}"
                //   datei-level-{n}        → data-pb-level="{n}"
                // `data-behaviour` is neutral because the underlying
                // concept is TEI-spec (see the TEI P5 Guidelines §23
                // on element documentation and its `<model>` slot).
                // `data-pb-level` carries the `pb` prefix because
                // `level` is a vendor idiom, not a TEI-spec concept.
                // Only marker classes not matched by this table
                // remain in the `class` attribute (the `datei-no-*`
                // family). See the `SourceModelExtractor` trait in
                // `crate::odd`.
                let mut projected_behaviour: Option<String> = None;
                let mut projected_level: Option<String> = None;
                // Concatenate load markers with the extra per-cell
                // markers (slot renderer path). Both slices are
                // borrowed; ownership is not required because the
                // sort/projection loop only reads `&str`.
                let load = markers.get(node_id).map(Vec::as_slice).unwrap_or(&[]);
                let extra = extra_markers_by_node
                    .and_then(|m| m.get(node_id))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if !load.is_empty() || !extra.is_empty() {
                    let mut sorted: Vec<&str> = load.iter().chain(extra.iter()).map(String::as_str).collect();
                    sorted.sort_unstable();
                    // First pass: extract projected prefixes into
                    // data-… attributes. These classes are consumed
                    // by the projection and MUST NOT appear in the
                    // emitted `class` attribute.
                    let mut class_only: Vec<&str> = Vec::with_capacity(sorted.len());
                    for c in &sorted {
                        if let Some(rest) = c.strip_prefix(BEHAVIOUR_PREFIX) {
                            projected_behaviour = Some(rest.to_string());
                        } else if let Some(rest) = c.strip_prefix(LEVEL_PREFIX) {
                            projected_level = Some(rest.to_string());
                        } else {
                            class_only.push(*c);
                        }
                    }
                    if !class_only.is_empty() {
                        out.push_str(" class=\"");
                        for (i, c) in class_only.iter().enumerate() {
                            if i > 0 {
                                out.push(' ');
                            }
                            out.push_str(&attr_escape(c));
                        }
                        out.push('"');
                    }
                }
                if let Some(b) = &projected_behaviour {
                    out.push_str(" data-behaviour=\"");
                    out.push_str(&attr_escape(b));
                    out.push('"');
                }
                if let Some(l) = &projected_level {
                    out.push_str(" data-pb-level=\"");
                    out.push_str(&attr_escape(l));
                    out.push('"');
                }
                for (k, v) in attrs {
                    let html_name = format!("data-{}", attr_name_to_data(k));
                    // The `data-datei-` namespace is DaTEI's own: a TEI attribute never claims a
                    // name in it.
                    if html_name.starts_with(ATTR_NAMESPACE) {
                        continue;
                    }
                    out.push(' ');
                    out.push_str(&html_name);
                    out.push_str("=\"");
                    out.push_str(&attr_escape(v));
                    out.push('"');
                }
                for (k, v) in datei_attrs.iter().filter(|(name, _)| is_datei_attr(name)) {
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    out.push_str(&attr_escape(v));
                    out.push('"');
                }
                out.push('>');
                let number = entries.and_then(|e| e.numbers.get(node_id)).copied();
                if let Some(n) = number {
                    out.push_str(&format!("<{LINK_MARKER_TAG}>{n}</{LINK_MARKER_TAG}>"));
                }
                let host = LinkHost { attrs, xml_id: xml_id.as_deref() };
                let mut close = OnClose::default();
                if let Some(back) = entries.and_then(|e| e.back_links.get(node_id)) {
                    let rendered = RenderedLink::read(&back.text, &back.label, number, host, &back.target);
                    match (back.at, rendered) {
                        (LinkAt::Start, Some(rendered)) => {
                            push_back_link(&mut out, &rendered, link_depth, emitted_ids);
                        }
                        (LinkAt::Start, None) => {}
                        (LinkAt::End, rendered) => close.back = rendered,
                    }
                }
                match links.and_then(|m| m.get(node_id)) {
                    Some(ElementLink::Entity(link)) if link_depth == 0 => {
                        out.push_str("<a class=\"");
                        out.push_str(LINK_ENTITY_CLASS);
                        out.push('"');
                        out.push_str(" href=\"");
                        out.push_str(&attr_escape(&link.href));
                        out.push_str("\">");
                        link_depth += 1;
                        close.anchor = true;
                    }
                    Some(ElementLink::Reference(link)) => match link.form {
                        ReferenceForm::Content if link_depth == 0 => {
                            out.push_str(&format!("<a class=\"{LINK_CONTENT_CLASS}"));
                            if link.kind != LinkKind::Edition {
                                out.push(' ');
                                out.push_str(LINK_EXTERNAL_CLASS);
                            }
                            out.push('"');
                            push_href(&mut out, &link.href, link.kind);
                            out.push('>');
                            link_depth += 1;
                            close.anchor = true;
                        }
                        ReferenceForm::Number { n, at: LinkAt::Start } => {
                            push_number(&mut out, &link.href, n, link_depth)
                        }
                        ReferenceForm::Number { n, at: LinkAt::End } => {
                            close.number = Some((&link.href, n));
                        }
                        ReferenceForm::Content => {}
                    },
                    Some(ElementLink::Popover(entries)) if link_depth == 0 => {
                        let id = claim_popover_id(emitted_ids);
                        out.push_str(&format!(
                            "<button type=\"button\" class=\"{LINK_TRIGGER_CLASS}\" popovertarget=\"{id}\">"
                        ));
                        link_depth += 1;
                        close.popover = Some((id, entries));
                    }
                    Some(ElementLink::Sign { sign, target }) => {
                        let rendered = RenderedLink::read(&sign.text, &sign.label, None, host, target);
                        match (sign.at, rendered) {
                            (LinkAt::Start, Some(rendered)) => {
                                push_sign(&mut out, &rendered, link_depth, emitted_ids);
                            }
                            (LinkAt::Start, None) => {}
                            (LinkAt::End, rendered) => close.sign = rendered,
                        }
                    }
                    _ => {}
                }
                on_close.push(close);
            }
            RenderEvent::Close { name, namespace } => {
                let close = on_close.pop().unwrap_or_default();
                if close.anchor {
                    out.push_str("</a>");
                    link_depth -= 1;
                }
                if let Some((id, entries)) = close.popover {
                    out.push_str("</button>");
                    link_depth -= 1;
                    push_popover(&mut out, &id, entries);
                }
                if let Some(sign) = close.sign {
                    push_sign(&mut out, &sign, link_depth, emitted_ids);
                }
                if let Some((href, n)) = close.number {
                    push_number(&mut out, href, n, link_depth);
                }
                if let Some(back) = close.back {
                    push_back_link(&mut out, &back, link_depth, emitted_ids);
                }
                out.push_str("</");
                push_tag_name(&mut out, namespace, name);
                out.push('>');
            }
            RenderEvent::Text { node_id, text } => match marks.and_then(|m| m.get(node_id)) {
                None => out.push_str(&text_escape(text)),
                Some(segments) => push_marked(&mut out, text, segments, emitted_ids),
            },
            RenderEvent::LabelInsert { text } => {
                // Value-variant labels render as a dedicated child
                // element the user can style. Single class
                // `datei-label`, no data-* attributes. Text is
                // HTML-escaped like any other character data.
                let label = LABEL_CLASS;
                out.push_str(&format!("<{label} class=\"{label}\">"));
                out.push_str(&text_escape(text));
                out.push_str(&format!("</{label}>"));
            }
            // Each image is a link of its own, and a link inside a link is
            // not HTML: inside an element's link the group is left out.
            RenderEvent::IiifImages { html } if link_depth == 0 => out.push_str(html),
            RenderEvent::IiifImages { .. } => {}
            RenderEvent::Space => out.push(' '),
        }
    }
    out
}

/// An element's link to its register entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityLink {
    pub href: String,
}

/// An element's link to its one destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceLink {
    /// A fragment on the page, the address of a unit landing on the
    /// destination, or an external URL.
    pub href: String,
    pub kind: LinkKind,
    pub form: ReferenceForm,
}

/// Where a link leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// A place in the edition.
    Edition,
    /// An `http` or `https` address.
    Web,
    /// A `mailto` address.
    Mail,
}

/// How a reference shows its link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceForm {
    /// The entry's number, as a link at `at` of the element.
    Number { n: usize, at: LinkAt },
    /// The element's content, as a link.
    Content,
}

/// What links an element: its register entity, or a reference to one
/// destination or to several, by its content or number, or by its sign.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElementLink {
    Entity(EntityLink),
    Reference(ReferenceLink),
    /// The destinations of a reference with several, in listed order.
    Popover(Vec<PopoverEntry>),
    /// The link of a reference whose row links a sign, to one destination
    /// or to several.
    Sign {
        sign: CompiledSign,
        target: LinkOrPopover,
    },
}

/// What a sign or a back-link links: one destination, or the popover of
/// several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkOrPopover {
    Link { href: String, kind: LinkKind },
    Popover(Vec<PopoverEntry>),
}

/// One destination listed in a reference's popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopoverEntry {
    pub href: String,
    pub kind: LinkKind,
    pub label: String,
}

/// The link of each linked element, by node.
pub type ElementLinkMap = HashMap<NodeId, ElementLink>;

/// The decorations of entries, by entry node.
#[derive(Clone, Copy)]
pub struct EntryDecorations<'a> {
    /// The number of each numbered entry.
    pub numbers: &'a HashMap<NodeId, usize>,
    /// The back-link of each entry that has one.
    pub back_links: &'a HashMap<NodeId, ResolvedBackLink>,
}

/// An entry's link back to the elements referring to it: one, or the
/// popover of several.
#[derive(Debug)]
pub struct ResolvedBackLink {
    pub target: LinkOrPopover,
    pub at: LinkAt,
    /// The visible text, read from the entry with its number.
    pub text: LinkText,
    /// The accessible name, read from the entry with its number.
    pub label: LinkText,
}

/// A sign or back-link whose text reads non-empty, its text and label
/// read from its host; a link whose text reads empty is not written.
struct RenderedLink<'a> {
    text: String,
    /// `None`: no `aria-label`.
    label: Option<String>,
    target: &'a LinkOrPopover,
}

impl<'a> RenderedLink<'a> {
    /// `text` and `label` read from `host` with `number`; `None` for a text
    /// that reads empty.
    fn read(
        text: &LinkText,
        label: &LinkText,
        number: Option<usize>,
        host: LinkHost<'_>,
        target: &'a LinkOrPopover,
    ) -> Option<Self> {
        Some(Self {
            text: text.render_visible(number, host)?,
            label: label.render_visible(number, host),
            target,
        })
    }
}

/// What an element's `Close` writes before its closing tag, in this order:
/// its own `</a>`, or its `</button>` and popover, or its end sign, its end
/// number, its back-link.
#[derive(Default)]
struct OnClose<'a> {
    /// The element opened a link of its own.
    anchor: bool,
    /// The element opened a popover trigger: the popover's id and entries.
    popover: Option<(String, &'a [PopoverEntry])>,
    /// The element's end sign.
    sign: Option<RenderedLink<'a>>,
    number: Option<(&'a str, usize)>,
    /// The element's end back-link.
    back: Option<RenderedLink<'a>>,
}

/// A sign: a link, or a button followed by its popover; its text alone
/// inside another link.
fn push_sign(out: &mut String, sign: &RenderedLink<'_>, link_depth: usize, emitted_ids: &mut HashSet<String>) {
    if link_depth > 0 {
        out.push_str(&text_escape(&sign.text));
        return;
    }
    let popover = match sign.target {
        LinkOrPopover::Link { href, kind } => {
            out.push_str(&format!("<a class=\"{LINK_SIGN_CLASS}"));
            if *kind != LinkKind::Edition {
                out.push(' ');
                out.push_str(LINK_EXTERNAL_CLASS);
            }
            out.push('"');
            push_href(out, href, *kind);
            None
        }
        LinkOrPopover::Popover(entries) => {
            let id = claim_popover_id(emitted_ids);
            out.push_str(&format!(
                "<button type=\"button\" class=\"{LINK_TRIGGER_CLASS} {LINK_SIGN_CLASS}\" popovertarget=\"{id}\""
            ));
            Some((id, entries))
        }
    };
    push_aria_label(out, sign.label.as_deref());
    out.push('>');
    out.push_str(&text_escape(&sign.text));
    match popover {
        None => out.push_str("</a>"),
        Some((id, entries)) => {
            out.push_str("</button>");
            push_popover(out, &id, entries);
        }
    }
}

/// ` aria-label="…"`, or nothing without a label.
fn push_aria_label(out: &mut String, label: Option<&str>) {
    if let Some(label) = label {
        out.push_str(" aria-label=\"");
        out.push_str(&attr_escape(label));
        out.push('"');
    }
}

/// The first popover id the page has not emitted, now emitted.
fn claim_popover_id(emitted_ids: &mut HashSet<String>) -> String {
    let mut n = 1;
    let mut id = format!("{LINK_POPOVER_CLASS}-{n}");
    while !emitted_ids.insert(id.clone()) {
        n += 1;
        id = format!("{LINK_POPOVER_CLASS}-{n}");
    }
    id
}

/// The popover `id`, one link per entry.
fn push_popover(out: &mut String, id: &str, entries: &[PopoverEntry]) {
    out.push_str(&format!("<span popover class=\"{LINK_POPOVER_CLASS}\" id=\"{id}\">"));
    for entry in entries {
        out.push_str("<a");
        if entry.kind != LinkKind::Edition {
            out.push_str(&format!(" class=\"{LINK_EXTERNAL_CLASS}\""));
        }
        push_href(out, &entry.href, entry.kind);
        out.push('>');
        out.push_str(&text_escape(&entry.label));
        out.push_str("</a>");
    }
    out.push_str("</span>");
}

/// ` href="…"`, and for a web address the attributes opening it in a new
/// tab.
fn push_href(out: &mut String, href: &str, kind: LinkKind) {
    out.push_str(" href=\"");
    out.push_str(&attr_escape(href));
    out.push('"');
    if kind == LinkKind::Web {
        out.push_str(" target=\"_blank\" rel=\"noopener noreferrer\"");
    }
}

/// A footnote number: a link, or plain text inside another link.
fn push_number(out: &mut String, href: &str, n: usize, link_depth: usize) {
    if link_depth > 0 {
        out.push_str(&n.to_string());
    } else {
        out.push_str(&format!("<a class=\"{LINK_NUMBER_CLASS}\" role=\"doc-noteref\" href=\""));
        out.push_str(&attr_escape(href));
        out.push_str("\">");
        out.push_str(&n.to_string());
        out.push_str("</a>");
    }
}

/// A back-link: a link, or a button followed by its popover; nothing
/// inside another link, since an `<a>` cannot nest.
fn push_back_link(out: &mut String, back: &RenderedLink<'_>, link_depth: usize, emitted_ids: &mut HashSet<String>) {
    if link_depth > 0 {
        return;
    }
    let popover = match back.target {
        LinkOrPopover::Link { href, kind } => {
            out.push_str(&format!("<a class=\"{LINK_BACK_CLASS}\" role=\"doc-backlink\""));
            push_href(out, href, *kind);
            None
        }
        LinkOrPopover::Popover(entries) => {
            let id = claim_popover_id(emitted_ids);
            out.push_str(&format!(
                "<button type=\"button\" class=\"{LINK_TRIGGER_CLASS} {LINK_BACK_CLASS}\" popovertarget=\"{id}\""
            ));
            Some((id, entries))
        }
    };
    push_aria_label(out, back.label.as_deref());
    out.push('>');
    out.push_str(&text_escape(&back.text));
    match popover {
        None => out.push_str("</a>"),
        Some((id, entries)) => {
            out.push_str("</button>");
            push_popover(out, &id, entries);
        }
    }
}

/// `text` with its `segments` drawn as marks; each part escaped.
fn push_marked(out: &mut String, text: &str, segments: &[MarkSegment], emitted_ids: &mut HashSet<String>) {
    let mut chars = text.chars();
    let mut at = 0;
    for segment in segments {
        let before: String = chars.by_ref().take(segment.start - at).collect();
        out.push_str(&text_escape(&before));
        let marked: String = chars.by_ref().take(segment.end - segment.start).collect();
        out.push_str(&format!("<mark class=\"{SEARCH_HIT_CLASS}"));
        if segment.approximate {
            out.push_str(&format!(" {SEARCH_HIT_APPROXIMATE_CLASS}"));
        }
        out.push('"');
        if emitted_ids.insert(segment.id.clone()) {
            out.push_str(" id=\"");
            out.push_str(&attr_escape(&segment.id));
            out.push('"');
            if segment.requested {
                out.push_str(" tabindex=\"-1\" autofocus");
            }
        }
        out.push('>');
        out.push_str(&text_escape(&marked));
        out.push_str("</mark>");
        at = segment.end;
    }
    out.push_str(&text_escape(&chars.collect::<String>()));
}

/// Push the HTML tag of an element, lowercased. TEI default-NS (`None`)
/// maps to `tei-{name}`; foreign-NS (`Some(uri)`) maps to `tei-x-{name}`
/// so the local name cannot collide with a TEI element of the same name.
fn push_tag_name(out: &mut String, namespace: &Option<String>, name: &str) {
    out.push_str(match namespace {
        None => TEI_PREFIX,
        Some(_) => FOREIGN_PREFIX,
    });
    if name.is_ascii() {
        out.extend(name.chars().map(|c| c.to_ascii_lowercase()));
    } else {
        out.push_str(&name.to_lowercase());
    }
}

/// Translate a TEI attribute name to its `data-…` form.
///
/// TEI attributes are typically lowercase or camelCase; we lowercase
/// them and replace `:` with `-` so namespaced names like `xml:lang`
/// become `data-xml-lang`. (`xml:id` itself never reaches this path —
/// it's stored separately in `nodes.xml_id` and handled in `Open`.)
fn attr_name_to_data(name: &str) -> String {
    name.to_lowercase().replace(':', "-")
}

/// Whether `name` is an attribute DaTEI may stamp: inside [`ATTR_NAMESPACE`], then lowercase
/// letters, digits and hyphens.
fn is_datei_attr(name: &str) -> bool {
    name.strip_prefix(ATTR_NAMESPACE).is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// HTML-escape an attribute value (`&`, `"`, `<`, `>`).
pub fn attr_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// HTML-escape character data (`&`, `<`, `>`). Quotes are not escaped
/// in text content — only in attribute values.
pub fn text_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Convenience: empty markers map used by tests that don't exercise
    /// the marker-class emission path.
    fn no_markers() -> HashMap<NodeId, Vec<String>> {
        HashMap::new()
    }

    #[test]
    fn open_emits_tei_with_attrs_and_xml_id() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "persName".to_string(),
                namespace: None,
                xml_id: Some("p1".to_string()),
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![
                    ("type".to_string(), "author".to_string()),
                    ("ref".to_string(), "#a & b".to_string()),
                ],
            },
            RenderEvent::Text { node_id: NodeId(0), text: "Hello < world".to_string() },
            RenderEvent::Close { name: "persName".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(
            html,
            r##"<tei-persname data-xml-id="p1" data-type="author" data-ref="#a &amp; b">Hello &lt; world</tei-persname>"##
        );
    }

    #[test]
    fn test_open_tei_attribute_colliding_with_datei_attribute_loses() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "w".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![("data-datei-form-text".to_string(), "kept".to_string())],
                attrs: vec![("datei-form-text".to_string(), "tei".to_string())],
            },
            RenderEvent::Close { name: "w".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(html, r#"<tei-w data-datei-form-text="kept"></tei-w>"#);
    }

    #[test]
    fn test_open_tei_attribute_inside_the_datei_namespace_is_dropped() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "w".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![
                    ("datei-level-corrections".to_string(), "sic".to_string()),
                    ("DATEI-x".to_string(), "y".to_string()),
                    ("norm".to_string(), "n".to_string()),
                ],
            },
            RenderEvent::Close { name: "w".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(html, r#"<tei-w data-norm="n"></tei-w>"#);
    }

    #[test]
    fn test_open_datei_attribute_with_an_invalid_name_is_skipped() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "w".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![
                    ("onclick".to_string(), "x".to_string()),
                    ("data-datei-a b".to_string(), "x".to_string()),
                    ("data-datei-ok".to_string(), "v".to_string()),
                ],
                attrs: vec![],
            },
            RenderEvent::Close { name: "w".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(html, r#"<tei-w data-datei-ok="v"></tei-w>"#);
    }

    #[test]
    fn xml_lang_becomes_data_xml_lang() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "p".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![("xml:lang".to_string(), "de".to_string())],
            },
            RenderEvent::Close { name: "p".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(html, r#"<tei-p data-xml-lang="de"></tei-p>"#);
    }

    /// Foreign-NS elements use the `tei-x-` prefix and carry
    /// `data-ns="{uri}"`. The local name cannot collide with a TEI
    /// element of the same name (the renderer always lowercases).
    #[test]
    fn foreign_namespace_emits_tei_x_prefix_and_data_ns() {
        let svg_ns = "http://www.w3.org/2000/svg";
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "svg".to_string(),
                namespace: Some(svg_ns.to_string()),
                xml_id: Some("fig1".to_string()),
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![("width".to_string(), "100".to_string())],
            },
            RenderEvent::Close { name: "svg".to_string(), namespace: Some(svg_ns.to_string()) },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(
            html,
            r#"<tei-x-svg data-ns="http://www.w3.org/2000/svg" data-xml-id="fig1" data-width="100"></tei-x-svg>"#
        );
    }

    /// A `<title>` in SVG must not collide with a TEI `<title>`. The
    /// `tei-x-` prefix is the disambiguator.
    #[test]
    fn foreign_and_tei_same_local_name_use_distinct_prefixes() {
        let svg_ns = "http://www.w3.org/2000/svg";
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "title".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![],
            },
            RenderEvent::Text { node_id: NodeId(0), text: "TEI title".to_string() },
            RenderEvent::Close { name: "title".to_string(), namespace: None },
            RenderEvent::Open {
                node_id: NodeId(2),
                name: "title".to_string(),
                namespace: Some(svg_ns.to_string()),
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![],
            },
            RenderEvent::Text { node_id: NodeId(0), text: "SVG title".to_string() },
            RenderEvent::Close {
                name: "title".to_string(),
                namespace: Some(svg_ns.to_string()),
            },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(
            html,
            r#"<tei-title>TEI title</tei-title><tei-x-title data-ns="http://www.w3.org/2000/svg">SVG title</tei-x-title>"#
        );
    }

    /// Marker classes are emitted alphabetically sorted, space-
    /// separated, with no leading/trailing whitespace.
    /// Storage order in `node_marker_classes` is irrelevant — the
    /// sort happens at emit time. This test feeds markers in a
    /// shuffled order to prove the renderer is order-independent.
    #[test]
    fn marker_classes_emitted_alphabetically_independent_of_input_order() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(7),
                name: "hi".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![],
            },
            RenderEvent::Close { name: "hi".to_string(), namespace: None },
        ];
        // Shuffled input order: type before rend, rendition between.
        let mut markers: HashMap<NodeId, Vec<String>> = HashMap::new();
        markers.insert(
            NodeId(7),
            vec![
                "datei-no-type".to_string(),
                "datei-no-rendition".to_string(),
                "datei-no-rend".to_string(),
            ],
        );
        let html = render_events_to_html(&events, &markers);
        assert_eq!(
            html,
            r#"<tei-hi class="datei-no-rend datei-no-rendition datei-no-type"></tei-hi>"#
        );
    }

    /// Nodes absent from the markers map emit no `class="…"`
    /// attribute (absent and empty are equivalent).
    #[test]
    fn no_markers_means_no_class_attribute() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(7),
                name: "hi".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![("rend".to_string(), "bold".to_string())],
            },
            RenderEvent::Close { name: "hi".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(html, r#"<tei-hi data-rend="bold"></tei-hi>"#);
    }

    /// `datei-behaviour-…` and `datei-level-…` marker classes are
    /// projected onto the same element as `data-behaviour="…"` and
    /// `data-pb-level="…"` attributes (the `pb` prefix on level
    /// marks it as Publisher-idiomatic; behaviour is a TEI P5 spec
    /// concept and needs no prefix). The projected marker classes
    /// are consumed by the projection and MUST NOT appear in the
    /// emitted `class` attribute; only unprojected markers (e.g. the
    /// `datei-no-*` family) remain there.
    #[test]
    fn behaviour_and_level_markers_project_to_data_attributes() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "head".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![("type".to_string(), "chapter".to_string())],
            },
            RenderEvent::Text { node_id: NodeId(0), text: "H".to_string() },
            RenderEvent::Close { name: "head".to_string(), namespace: None },
        ];
        let mut markers: HashMap<NodeId, Vec<String>> = HashMap::new();
        markers.insert(
            NodeId(1),
            vec![
                "datei-behaviour-heading".to_string(),
                "datei-level-2".to_string(),
                "datei-no-rendition".to_string(),
            ],
        );
        let html = render_events_to_html(&events, &markers);
        assert_eq!(
            html,
            r#"<tei-head class="datei-no-rendition" data-behaviour="heading" data-pb-level="2" data-type="chapter">H</tei-head>"#
        );
    }

    /// When every marker class is projected (no `datei-no-*` markers),
    /// the element emits only the projected `data-…` attributes and
    /// no `class` attribute at all.
    #[test]
    fn only_projected_markers_emit_no_class_attribute() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "head".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![],
            },
            RenderEvent::Close { name: "head".to_string(), namespace: None },
        ];
        let mut markers: HashMap<NodeId, Vec<String>> = HashMap::new();
        markers.insert(
            NodeId(1),
            vec!["datei-behaviour-heading".to_string(), "datei-level-2".to_string()],
        );
        let html = render_events_to_html(&events, &markers);
        assert_eq!(html, r#"<tei-head data-behaviour="heading" data-pb-level="2"></tei-head>"#);
    }

    /// Nodes carrying only `datei-no-*` markers get no
    /// `data-behaviour` and no `data-pb-level` attributes (regression
    /// against accidental projection of the wrong prefix family).
    #[test]
    fn datei_no_markers_do_not_project_to_data_attributes() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "hi".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![],
            },
            RenderEvent::Close { name: "hi".to_string(), namespace: None },
        ];
        let mut markers: HashMap<NodeId, Vec<String>> = HashMap::new();
        markers.insert(NodeId(1), vec!["datei-no-rend".to_string(), "datei-no-type".to_string()]);
        let html = render_events_to_html(&events, &markers);
        assert_eq!(html, r#"<tei-hi class="datei-no-rend datei-no-type"></tei-hi>"#);
    }

    /// `class="…"` precedes `data-…` attributes (cosmetic ordering
    /// per the existing emitter — namespace, xml_id, class, then
    /// attrs).
    #[test]
    fn class_appears_before_data_attributes() {
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "hi".to_string(),
                namespace: None,
                xml_id: Some("h1".to_string()),
                durable_id: None,
                datei_attrs: vec![],
                attrs: vec![("type".to_string(), "x".to_string())],
            },
            RenderEvent::Close { name: "hi".to_string(), namespace: None },
        ];
        let mut markers: HashMap<NodeId, Vec<String>> = HashMap::new();
        markers.insert(NodeId(1), vec!["datei-no-rend".to_string()]);
        let html = render_events_to_html(&events, &markers);
        assert_eq!(
            html,
            r#"<tei-hi data-xml-id="h1" class="datei-no-rend" data-type="x"></tei-hi>"#
        );
    }
    fn open_with_id(name: &str, node: i64, durable: Option<&str>) -> RenderEvent {
        RenderEvent::Open {
            node_id: NodeId(node),
            name: name.to_string(),
            namespace: None,
            xml_id: None,
            durable_id: durable.map(str::to_string),
            datei_attrs: vec![],
            attrs: vec![],
        }
    }

    #[test]
    fn datei_attrs_and_form_text_are_escaped() {
        let hostile = "\"><script>";
        let events = vec![
            RenderEvent::Open {
                node_id: NodeId(1),
                name: "w".to_string(),
                namespace: None,
                xml_id: None,
                durable_id: None,
                datei_attrs: vec![("data-datei-form-text".to_string(), hostile.to_string())],
                attrs: vec![("norm".to_string(), hostile.to_string())],
            },
            RenderEvent::Text { node_id: NodeId(2), text: hostile.to_string() },
            RenderEvent::Close { name: "w".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &no_markers());
        assert_eq!(
            html,
            r#"<tei-w data-norm="&quot;&gt;&lt;script&gt;" data-datei-form-text="&quot;&gt;&lt;script&gt;">"&gt;&lt;script&gt;</tei-w>"#
        );
        assert!(!html.contains("<script>"));
    }

    /// The durable id is the first attribute on the tag — before
    /// `data-ns`/`data-xml-id` — so it reads where a reader expects it.
    #[test]
    fn durable_id_is_emitted_first() {
        let events = vec![
            open_with_id("p", 1, Some("abc123~KELLER.G")),
            RenderEvent::Close { name: "p".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &HashMap::new());
        assert_eq!(html, r#"<tei-p id="abc123~KELLER.G"></tei-p>"#);
    }

    #[test]
    fn a_node_without_a_durable_id_emits_no_id_attribute() {
        let events = vec![
            open_with_id("p", 1, None),
            RenderEvent::Close { name: "p".to_string(), namespace: None },
        ];
        let html = render_events_to_html(&events, &HashMap::new());
        assert_eq!(html, "<tei-p></tei-p>");
    }

    /// An HTML `id` must be unique per page. A grid page renders each cell
    /// in a separate call and a `dom_equivalent` slot reopens the ancestor
    /// chain inside every cell, so the same node is opened more than once
    /// — only the first render carries the `id`.
    #[test]
    fn a_repeated_node_carries_the_id_only_once() {
        let mut seen = HashSet::new();
        let cell = |seen: &mut HashSet<String>| {
            let events = vec![
                open_with_id("body", 1, Some("abc123~1")),
                open_with_id("p", 2, Some("abc123~2")),
                RenderEvent::Close { name: "p".to_string(), namespace: None },
                RenderEvent::Close { name: "body".to_string(), namespace: None },
            ];
            render_events_to_html_dedup(&events, &HashMap::new(), None, None, None, None, seen)
        };

        let first = cell(&mut seen);
        let second = cell(&mut seen);
        assert!(first.contains(r#"id="abc123~1""#));
        assert!(first.contains(r#"id="abc123~2""#));
        assert!(
            !second.contains(" id="),
            "a second render of the same nodes must not repeat their ids: {second}"
        );
    }

    /// Each call owns its own set unless the caller shares one, so a
    /// single-call page is unaffected by the dedup.
    #[test]
    fn separate_calls_each_emit_their_ids() {
        let events = vec![
            open_with_id("p", 1, Some("abc123~1")),
            RenderEvent::Close { name: "p".to_string(), namespace: None },
        ];
        let a = render_events_to_html(&events, &HashMap::new());
        let b = render_events_to_html(&events, &HashMap::new());
        assert_eq!(a, b);
        assert!(a.contains(r#"id="abc123~1""#));
    }

    fn close(name: &str) -> RenderEvent {
        RenderEvent::Close { name: name.to_string(), namespace: None }
    }

    fn label(text: &str) -> RenderEvent {
        RenderEvent::LabelInsert { text: text.to_string() }
    }

    fn reference(node: i64, form: ReferenceForm) -> ElementLinkMap {
        HashMap::from([(
            NodeId(node),
            ElementLink::Reference(ReferenceLink { href: "#fn1".to_string(), kind: LinkKind::Edition, form }),
        )])
    }

    fn content_to(href: &str, kind: LinkKind) -> String {
        let events = [
            open_with_id("ref", 1, None),
            RenderEvent::Text { node_id: NodeId(0), text: "x".to_string() },
            close("ref"),
        ];
        let links = HashMap::from([(
            NodeId(1),
            ElementLink::Reference(ReferenceLink { href: href.to_string(), kind, form: ReferenceForm::Content }),
        )]);
        render_linked(&events, &links)
    }

    #[test]
    fn a_web_link_opens_a_new_tab_without_access_to_the_page() {
        assert_eq!(
            content_to("https://example.org/?a=\"<b>&c", LinkKind::Web),
            r##"<tei-ref><a class="datei-link-content datei-link-external" href="https://example.org/?a=&quot;&lt;b&gt;&amp;c" target="_blank" rel="noopener noreferrer">x</a></tei-ref>"##
        );
    }

    #[test]
    fn a_mail_link_is_external_and_opens_in_place() {
        assert_eq!(
            content_to("mailto:info@example.org", LinkKind::Mail),
            r##"<tei-ref><a class="datei-link-content datei-link-external" href="mailto:info@example.org">x</a></tei-ref>"##
        );
    }

    fn render_linked(events: &[RenderEvent], links: &ElementLinkMap) -> String {
        render_events_to_html_dedup(events, &HashMap::new(), None, None, Some(links), None, &mut HashSet::new())
    }

    const NUMBER_LINK: &str = r##"<a class="datei-link-number" role="doc-noteref" href="#fn1">3</a>"##;

    #[test]
    fn an_entry_number_follows_the_open_tag_in_every_rendering() {
        let events = [open_with_id("note", 1, Some("n1")), close("note")];
        let numbers = HashMap::from([(NodeId(1), 4)]);
        let mut seen = HashSet::new();
        let mut render = || {
            render_events_to_html_dedup(
                &events,
                &HashMap::new(),
                None,
                None,
                None,
                Some(EntryDecorations { numbers: &numbers, back_links: &HashMap::new() }),
                &mut seen,
            )
        };
        assert_eq!(
            render(),
            r#"<tei-note id="n1"><datei-link-marker>4</datei-link-marker></tei-note>"#
        );
        assert_eq!(render(), "<tei-note><datei-link-marker>4</datei-link-marker></tei-note>");
    }

    #[test]
    fn a_number_at_start_precedes_a_start_label() {
        let events = [open_with_id("ref", 1, None), label("L"), close("ref")];
        let links = reference(1, ReferenceForm::Number { n: 3, at: LinkAt::Start });
        assert_eq!(
            render_linked(&events, &links),
            format!(r#"<tei-ref>{NUMBER_LINK}<datei-label class="datei-label">L</datei-label></tei-ref>"#)
        );
    }

    #[test]
    fn a_number_at_end_follows_an_end_label() {
        let events = [open_with_id("ref", 1, None), label("L"), close("ref")];
        let links = reference(1, ReferenceForm::Number { n: 3, at: LinkAt::End });
        assert_eq!(
            render_linked(&events, &links),
            format!(r#"<tei-ref><datei-label class="datei-label">L</datei-label>{NUMBER_LINK}</tei-ref>"#)
        );
    }

    #[test]
    fn a_content_link_wraps_the_content() {
        let events = [
            open_with_id("ref", 1, None),
            RenderEvent::Text { node_id: NodeId(0), text: "x".to_string() },
            close("ref"),
        ];
        let links = reference(1, ReferenceForm::Content);
        assert_eq!(
            render_linked(&events, &links),
            r##"<tei-ref><a class="datei-link-content" href="#fn1">x</a></tei-ref>"##
        );
    }

    #[test]
    fn a_number_inside_an_entity_link_is_plain_text() {
        let events = [
            open_with_id("persName", 1, None),
            open_with_id("ref", 2, None),
            close("ref"),
            close("persName"),
        ];
        let mut links = reference(2, ReferenceForm::Number { n: 3, at: LinkAt::Start });
        links.insert(NodeId(1), ElementLink::Entity(EntityLink { href: "/e".to_string() }));
        assert_eq!(
            render_linked(&events, &links),
            r#"<tei-persname><a class="datei-link-entity" href="/e"><tei-ref>3</tei-ref></a></tei-persname>"#
        );
    }

    fn inside_entity_link(form: ReferenceForm) -> (Vec<RenderEvent>, ElementLinkMap) {
        let events = vec![
            open_with_id("persName", 1, None),
            open_with_id("ref", 2, None),
            RenderEvent::Text { node_id: NodeId(0), text: "x".to_string() },
            close("ref"),
            close("persName"),
        ];
        let mut links = reference(2, form);
        links.insert(NodeId(1), ElementLink::Entity(EntityLink { href: "/e".to_string() }));
        (events, links)
    }

    #[test]
    fn a_number_at_end_inside_an_entity_link_is_plain_text() {
        let (events, links) = inside_entity_link(ReferenceForm::Number { n: 3, at: LinkAt::End });
        assert_eq!(
            render_linked(&events, &links),
            r#"<tei-persname><a class="datei-link-entity" href="/e"><tei-ref>x3</tei-ref></a></tei-persname>"#
        );
    }

    #[test]
    fn a_content_link_inside_an_entity_link_adds_no_anchor() {
        let (events, links) = inside_entity_link(ReferenceForm::Content);
        assert_eq!(
            render_linked(&events, &links),
            r#"<tei-persname><a class="datei-link-entity" href="/e"><tei-ref>x</tei-ref></a></tei-persname>"#
        );
    }

    fn popover(node: i64) -> (NodeId, ElementLink) {
        let entry =
            |href: &str, kind, label: &str| PopoverEntry { href: href.to_string(), kind, label: label.to_string() };
        (
            NodeId(node),
            ElementLink::Popover(vec![
                entry("/v1?at=b1#b1", LinkKind::Edition, "Erste: \"B\" <1> & 2"),
                entry("https://example.org/?a=1&b=2", LinkKind::Web, "https://example.org/?a=1&b=2"),
                entry("mailto:info@example.org", LinkKind::Mail, "mailto:info@example.org"),
            ]),
        )
    }

    const POPOVER_1: &str = concat!(
        r#"<span popover class="datei-link-popover" id="datei-link-popover-1">"#,
        r#"<a href="/v1?at=b1#b1">Erste: "B" &lt;1&gt; &amp; 2</a>"#,
        r#"<a class="datei-link-external" href="https://example.org/?a=1&amp;b=2" target="_blank" rel="noopener noreferrer">https://example.org/?a=1&amp;b=2</a>"#,
        r#"<a class="datei-link-external" href="mailto:info@example.org">mailto:info@example.org</a>"#,
        "</span>",
    );

    #[test]
    fn several_destinations_wrap_the_content_in_a_trigger_followed_by_its_popover() {
        let events = [
            open_with_id("ref", 1, None),
            RenderEvent::Text { node_id: NodeId(0), text: "x".to_string() },
            close("ref"),
        ];
        let links = HashMap::from([popover(1)]);
        assert_eq!(
            render_linked(&events, &links),
            format!(
                r#"<tei-ref><button type="button" class="datei-link-trigger" popovertarget="datei-link-popover-1">x</button>{POPOVER_1}</tei-ref>"#
            )
        );
    }

    #[test]
    fn a_link_inside_the_trigger_renders_as_text() {
        let events = [
            open_with_id("ref", 1, None),
            open_with_id("persName", 2, None),
            RenderEvent::Text { node_id: NodeId(0), text: "x".to_string() },
            close("persName"),
            close("ref"),
        ];
        let links = HashMap::from([
            popover(1),
            (NodeId(2), ElementLink::Entity(EntityLink { href: "/e".to_string() })),
        ]);
        assert_eq!(
            render_linked(&events, &links),
            format!(
                r#"<tei-ref><button type="button" class="datei-link-trigger" popovertarget="datei-link-popover-1"><tei-persname>x</tei-persname></button>{POPOVER_1}</tei-ref>"#
            )
        );
    }

    #[test]
    fn a_reference_with_several_destinations_inside_a_link_is_plain_content() {
        let (events, _) = inside_entity_link(ReferenceForm::Content);
        let links = HashMap::from([
            popover(2),
            (NodeId(1), ElementLink::Entity(EntityLink { href: "/e".to_string() })),
        ]);
        assert_eq!(
            render_linked(&events, &links),
            r#"<tei-persname><a class="datei-link-entity" href="/e"><tei-ref>x</tei-ref></a></tei-persname>"#
        );
    }

    /// Two triggers in a cell painted twice on one page: four popovers,
    /// each with its own id.
    #[test]
    fn every_popover_on_the_page_has_its_own_id() {
        let events = [
            open_with_id("p", 3, None),
            open_with_id("ref", 1, None),
            close("ref"),
            open_with_id("ref", 2, None),
            close("ref"),
            close("p"),
        ];
        let links = HashMap::from([popover(1), popover(2)]);
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for _ in 0..2 {
            let html = render_events_to_html_dedup(&events, &HashMap::new(), None, None, Some(&links), None, &mut seen);
            for part in html.split(r#"popovertarget=""#).skip(1) {
                let id = &part[..part.find('"').expect("id end")];
                assert!(html.contains(&format!(r#" id="{id}">"#)), "{html}");
                ids.push(id.to_string());
            }
        }
        assert_eq!(ids, [1, 2, 3, 4].map(|n| format!("datei-link-popover-{n}")));
    }

    fn sign(at: LinkAt) -> CompiledSign {
        sign_of(at, "<\"&>", "a \"b\" & <c>")
    }

    fn sign_of(at: LinkAt, text: &str, label: &str) -> CompiledSign {
        CompiledSign {
            at,
            text: LinkText::parse(text).unwrap(),
            label: LinkText::parse(label).unwrap(),
        }
    }

    /// The escaped text and label of [`sign`].
    const SIGN_LABEL: &str = r#"aria-label="a &quot;b&quot; &amp; &lt;c&gt;">&lt;"&amp;&gt;"#;

    fn ref_x() -> [RenderEvent; 3] {
        [open_with_id("ref", 1, None), text("x"), close("ref")]
    }

    /// `node`'s sign at `at`, linking to `target`.
    fn signed(node: i64, at: LinkAt, target: LinkOrPopover) -> ElementLinkMap {
        HashMap::from([(NodeId(node), ElementLink::Sign { sign: sign(at), target })])
    }

    fn to_fn1() -> LinkOrPopover {
        LinkOrPopover::Link { href: "#fn1".to_string(), kind: LinkKind::Edition }
    }

    fn to_several() -> LinkOrPopover {
        let (_, ElementLink::Popover(entries)) = popover(1) else {
            unreachable!()
        };
        LinkOrPopover::Popover(entries)
    }

    #[test]
    fn a_start_sign_links_before_the_unlinked_content() {
        let links = signed(1, LinkAt::Start, to_fn1());
        assert_eq!(
            render_linked(&ref_x(), &links),
            format!(r##"<tei-ref><a class="datei-link-sign" href="#fn1" {SIGN_LABEL}</a>x</tei-ref>"##)
        );
    }

    #[test]
    fn an_end_sign_out_of_the_edition_links_after_the_content() {
        let target = LinkOrPopover::Link {
            href: "https://example.org/?a=1&b=2".to_string(),
            kind: LinkKind::Web,
        };
        let links = signed(1, LinkAt::End, target);
        assert_eq!(
            render_linked(&ref_x(), &links),
            format!(
                r#"<tei-ref>x<a class="datei-link-sign datei-link-external" href="https://example.org/?a=1&amp;b=2" target="_blank" rel="noopener noreferrer" {SIGN_LABEL}</a></tei-ref>"#
            )
        );
    }

    #[test]
    fn a_sign_opens_the_popover_of_several_destinations() {
        let trigger = format!(
            r#"<button type="button" class="datei-link-trigger datei-link-sign" popovertarget="datei-link-popover-1" {SIGN_LABEL}</button>{POPOVER_1}"#
        );
        assert_eq!(
            render_linked(&ref_x(), &signed(1, LinkAt::Start, to_several())),
            format!("<tei-ref>{trigger}x</tei-ref>")
        );
        assert_eq!(
            render_linked(&ref_x(), &signed(1, LinkAt::End, to_several())),
            format!("<tei-ref>x{trigger}</tei-ref>")
        );
    }

    #[test]
    fn a_sign_inside_a_link_is_its_text() {
        let (events, mut links) = inside_entity_link(ReferenceForm::Content);
        for target in [to_fn1(), to_several()] {
            links.extend(signed(2, LinkAt::End, target));
            assert_eq!(
                render_linked(&events, &links),
                r#"<tei-persname><a class="datei-link-entity" href="/e"><tei-ref>x&lt;"&amp;&gt;</tei-ref></a></tei-persname>"#
            );
        }
    }

    #[test]
    fn an_end_sign_precedes_the_end_back_link() {
        let links = signed(1, LinkAt::End, to_fn1());
        let backs = HashMap::from([(NodeId(1), back(LinkAt::End, "↩", "Back"))]);
        let back_link = r##"<a class="datei-link-back" role="doc-backlink" href="#r~1" aria-label="Back">↩</a>"##;
        assert_eq!(
            render_decorated(&ref_x(), &links, &HashMap::new(), &backs),
            format!(r##"<tei-ref>x<a class="datei-link-sign" href="#fn1" {SIGN_LABEL}</a>{back_link}</tei-ref>"##)
        );
    }

    fn back(at: LinkAt, text: &str, label: &str) -> ResolvedBackLink {
        ResolvedBackLink {
            target: LinkOrPopover::Link { href: "#r~1".to_string(), kind: LinkKind::Edition },
            at,
            text: LinkText::parse(text).unwrap(),
            label: LinkText::parse(label).unwrap(),
        }
    }

    fn render_decorated(
        events: &[RenderEvent],
        links: &ElementLinkMap,
        numbers: &HashMap<NodeId, usize>,
        back_links: &HashMap<NodeId, ResolvedBackLink>,
    ) -> String {
        render_events_to_html_dedup(
            events,
            &HashMap::new(),
            None,
            None,
            Some(links),
            Some(EntryDecorations { numbers, back_links }),
            &mut HashSet::new(),
        )
    }

    fn text(t: &str) -> RenderEvent {
        RenderEvent::Text { node_id: NodeId(0), text: t.to_string() }
    }

    const BACK_LINK: &str =
        r##"<a class="datei-link-back" role="doc-backlink" href="#r~1" aria-label="Back to 4">↩</a>"##;

    #[test]
    fn a_start_back_link_follows_the_number_and_precedes_the_own_link() {
        let events = [open_with_id("note", 1, None), text("x"), close("note")];
        let links = reference(1, ReferenceForm::Content);
        let numbers = HashMap::from([(NodeId(1), 4)]);
        let backs = HashMap::from([(NodeId(1), back(LinkAt::Start, "↩", "Back to {n}"))]);
        assert_eq!(
            render_decorated(&events, &links, &numbers, &backs),
            format!(
                r##"<tei-note><datei-link-marker>4</datei-link-marker>{BACK_LINK}<a class="datei-link-content" href="#fn1">x</a></tei-note>"##
            )
        );
    }

    #[test]
    fn an_end_back_link_follows_the_own_link_and_the_end_number() {
        let events = [open_with_id("note", 1, None), text("x"), close("note")];
        let numbers = HashMap::from([(NodeId(1), 4)]);
        let backs = HashMap::from([(NodeId(1), back(LinkAt::End, "↩", "Back to {n}"))]);

        let content = reference(1, ReferenceForm::Content);
        assert_eq!(
            render_decorated(&events, &content, &numbers, &backs),
            format!(
                r##"<tei-note><datei-link-marker>4</datei-link-marker><a class="datei-link-content" href="#fn1">x</a>{BACK_LINK}</tei-note>"##
            )
        );

        let end_number = reference(1, ReferenceForm::Number { n: 3, at: LinkAt::End });
        assert_eq!(
            render_decorated(&events, &end_number, &numbers, &backs),
            format!(r#"<tei-note><datei-link-marker>4</datei-link-marker>x{NUMBER_LINK}{BACK_LINK}</tei-note>"#)
        );

        let entity = HashMap::from([(NodeId(1), ElementLink::Entity(EntityLink { href: "/e".to_string() }))]);
        assert_eq!(
            render_decorated(&events, &entity, &numbers, &backs),
            format!(
                r#"<tei-note><datei-link-marker>4</datei-link-marker><a class="datei-link-entity" href="/e">x</a>{BACK_LINK}</tei-note>"#
            )
        );
    }

    #[test]
    fn a_back_link_label_without_a_number_drops_n_and_a_space_beside_it() {
        let events = [open_with_id("note", 1, None), close("note")];
        for (label, read) in [
            ("Back to {n}", "Back to"),
            ("{n} back", "back"),
            ("Back {n} here", "Back here"),
            ("Back{n}", "Back"),
        ] {
            let backs = HashMap::from([(NodeId(1), back(LinkAt::End, "↩", label))]);
            assert_eq!(
                render_decorated(&events, &HashMap::new(), &HashMap::new(), &backs),
                format!(
                    r##"<tei-note><a class="datei-link-back" role="doc-backlink" href="#r~1" aria-label="{read}">↩</a></tei-note>"##
                )
            );
        }
    }

    #[test]
    fn a_back_link_escapes_its_text_and_label() {
        let events = [open_with_id("note", 1, None), close("note")];
        let backs = HashMap::from([(NodeId(1), back(LinkAt::End, r#"<"&>"#, r#"a "b" & <c>"#))]);
        assert_eq!(
            render_decorated(&events, &HashMap::new(), &HashMap::new(), &backs),
            r##"<tei-note><a class="datei-link-back" role="doc-backlink" href="#r~1" aria-label="a &quot;b&quot; &amp; &lt;c&gt;">&lt;"&amp;&gt;</a></tei-note>"##
        );
    }

    #[test]
    fn a_back_link_to_several_opens_their_popover() {
        let events = [open_with_id("note", 1, None), text("x"), close("note")];
        let numbers = HashMap::from([(NodeId(1), 4)]);
        let trigger = format!(
            r#"<button type="button" class="datei-link-trigger datei-link-back" popovertarget="datei-link-popover-1" aria-label="Back to 4">↩</button>{POPOVER_1}"#
        );
        for (at, expected) in [
            (
                LinkAt::Start,
                format!("<tei-note><datei-link-marker>4</datei-link-marker>{trigger}x</tei-note>"),
            ),
            (
                LinkAt::End,
                format!("<tei-note><datei-link-marker>4</datei-link-marker>x{trigger}</tei-note>"),
            ),
        ] {
            let backs = HashMap::from([(
                NodeId(1),
                ResolvedBackLink { target: to_several(), ..back(at, "↩", "Back to {n}") },
            )]);
            assert_eq!(render_decorated(&events, &HashMap::new(), &numbers, &backs), expected);
        }
    }

    #[test]
    fn a_target_inside_an_ancestor_link_renders_its_number_and_content_as_written() {
        let events = [
            open_with_id("persName", 1, None),
            open_with_id("note", 2, None),
            text("x"),
            close("note"),
            close("persName"),
        ];
        let links = HashMap::from([(NodeId(1), ElementLink::Entity(EntityLink { href: "/e".to_string() }))]);
        let numbers = HashMap::from([(NodeId(2), 4)]);
        for at in [LinkAt::Start, LinkAt::End] {
            let backs = HashMap::from([(NodeId(2), back(at, "↩", "Back"))]);
            assert_eq!(
                render_decorated(&events, &links, &numbers, &backs),
                r#"<tei-persname><a class="datei-link-entity" href="/e"><tei-note><datei-link-marker>4</datei-link-marker>x</tei-note></a></tei-persname>"#
            );
        }
    }

    /// `name`'s open with the attribute pairs `attrs` and `xml_id`.
    fn open_host(name: &str, node: i64, attrs: &[(&str, &str)], xml_id: Option<&str>) -> RenderEvent {
        RenderEvent::Open {
            node_id: NodeId(node),
            name: name.to_string(),
            namespace: None,
            xml_id: xml_id.map(str::to_string),
            durable_id: None,
            datei_attrs: vec![],
            attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }

    /// A reference `ref` carrying `n`, holding `x`.
    fn ref_n(n: Option<&str>) -> Vec<RenderEvent> {
        let attrs: Vec<(&str, &str)> = n.map(|n| ("n", n)).into_iter().collect();
        vec![open_host("ref", 1, &attrs, None), text("x"), close("ref")]
    }

    fn signed_as(at: LinkAt, text: &str, label: &str) -> ElementLinkMap {
        HashMap::from([(
            NodeId(1),
            ElementLink::Sign { sign: sign_of(at, text, label), target: to_fn1() },
        )])
    }

    /// An entry `note` (node 2) carrying `attrs`, with its back-link.
    fn render_entry(attrs: &[(&str, &str)], number: Option<usize>, text: &str, label: &str) -> String {
        let events = [open_host("note", 2, attrs, None), close("note")];
        let numbers: HashMap<NodeId, usize> = number.map(|n| (NodeId(2), n)).into_iter().collect();
        let backs = HashMap::from([(NodeId(2), back(LinkAt::End, text, label))]);
        render_decorated(&events, &HashMap::new(), &numbers, &backs)
    }

    #[test]
    fn a_back_link_and_a_sign_read_their_own_host() {
        let mut events = ref_n(Some("r"));
        events.extend([open_host("note", 2, &[("n", "a")], None), close("note")]);
        let links = signed_as(LinkAt::End, "{@n}", "Go to {@n}");
        let backs = HashMap::from([(NodeId(2), back(LinkAt::End, "↩ {@n}", "Back to note {@n}"))]);
        assert_eq!(
            render_decorated(&events, &links, &HashMap::new(), &backs),
            r##"<tei-ref data-n="r">x<a class="datei-link-sign" href="#fn1" aria-label="Go to r">r</a></tei-ref><tei-note data-n="a"><a class="datei-link-back" role="doc-backlink" href="#r~1" aria-label="Back to note a">↩ a</a></tei-note>"##
        );
    }

    #[test]
    fn a_back_link_label_reads_the_number_and_the_entry_attribute() {
        assert_eq!(
            render_entry(&[("n", "a")], Some(4), "↩", "Back to note {n}, {@n}"),
            r##"<tei-note data-n="a"><datei-link-marker>4</datei-link-marker><a class="datei-link-back" role="doc-backlink" href="#r~1" aria-label="Back to note 4, a">↩</a></tei-note>"##
        );
    }

    #[test]
    fn a_missing_entry_attribute_drops_with_its_space() {
        assert_eq!(
            render_entry(&[], None, "↩", "Back to note {@n}"),
            r##"<tei-note><a class="datei-link-back" role="doc-backlink" href="#r~1" aria-label="Back to note">↩</a></tei-note>"##
        );
    }

    #[test]
    fn a_back_link_whose_text_reads_empty_is_not_written() {
        assert_eq!(
            render_entry(&[], Some(4), "{@n}", "Back"),
            "<tei-note><datei-link-marker>4</datei-link-marker></tei-note>"
        );
        assert_eq!(
            render_entry(&[("n", " ")], None, "{@n}", "Back"),
            r#"<tei-note data-n=" "></tei-note>"#
        );
    }

    #[test]
    fn a_back_link_whose_label_reads_empty_has_no_aria_label() {
        assert_eq!(
            render_entry(&[], None, "↩", "{@type}"),
            r##"<tei-note><a class="datei-link-back" role="doc-backlink" href="#r~1">↩</a></tei-note>"##
        );
    }

    #[test]
    fn a_sign_reads_the_reference_attribute_at_either_edge() {
        let sign = r##"<a class="datei-link-sign" href="#fn1" aria-label="Go to r">r</a>"##;
        assert_eq!(
            render_linked(&ref_n(Some("r")), &signed_as(LinkAt::Start, "{@n}", "Go to {@n}")),
            format!(r#"<tei-ref data-n="r">{sign}x</tei-ref>"#)
        );
        assert_eq!(
            render_linked(&ref_n(Some("r")), &signed_as(LinkAt::End, "{@n}", "Go to {@n}")),
            format!(r#"<tei-ref data-n="r">x{sign}</tei-ref>"#)
        );
    }

    #[test]
    fn a_sign_without_its_attribute_is_not_written_and_the_content_stays_unlinked() {
        for at in [LinkAt::Start, LinkAt::End] {
            assert_eq!(
                render_linked(&ref_n(None), &signed_as(at, "{@n}", "Go to {@n}")),
                "<tei-ref>x</tei-ref>"
            );
        }
    }

    #[test]
    fn a_sign_whose_label_reads_empty_has_no_aria_label() {
        assert_eq!(
            render_linked(&ref_n(Some("r")), &signed_as(LinkAt::End, "{@n}", "{@type}")),
            r##"<tei-ref data-n="r">x<a class="datei-link-sign" href="#fn1">r</a></tei-ref>"##
        );
    }

    #[test]
    fn a_substituted_value_is_escaped() {
        let html = render_linked(&ref_n(Some(r#""<&>"#)), &signed_as(LinkAt::End, "{@n}", "Go to {@n}"));
        assert!(
            html.contains(r#"aria-label="Go to &quot;&lt;&amp;&gt;">"&lt;&amp;&gt;</a>"#),
            "{html}"
        );
    }

    #[test]
    fn xml_id_reads_the_host_id_as_rendered() {
        let events = [open_host("ref", 1, &[], Some("n1-2")), text("x"), close("ref")];
        let html = render_linked(&events, &signed_as(LinkAt::End, "→", "Go to {@xml:id}"));
        assert!(html.contains(r#"aria-label="Go to n1-2""#), "{html}");
    }

    #[test]
    fn a_sign_inside_a_link_writes_its_rendered_text() {
        let (mut events, mut links) = inside_entity_link(ReferenceForm::Content);
        events[1] = open_host("ref", 2, &[("n", "r")], None);
        links.insert(
            NodeId(2),
            ElementLink::Sign { sign: sign_of(LinkAt::End, "[{@n}]", "Go"), target: to_fn1() },
        );
        assert_eq!(
            render_linked(&events, &links),
            r#"<tei-persname><a class="datei-link-entity" href="/e"><tei-ref data-n="r">x[r]</tei-ref></a></tei-persname>"#
        );
    }

    #[test]
    fn test_image_group_is_written_verbatim_and_left_out_inside_an_elements_link() {
        let group = || RenderEvent::IiifImages {
            html: "<span class=\"datei-iiif-image\"><a href=\"i\">i</a></span>".into(),
        };
        let events = [open_with_id("pb", 1, None), group(), close("pb")];
        assert_eq!(
            render_linked(&events, &HashMap::new()),
            r#"<tei-pb><span class="datei-iiif-image"><a href="i">i</a></span></tei-pb>"#
        );
        let links = HashMap::from([(NodeId(1), ElementLink::Entity(EntityLink { href: "/e".to_string() }))]);
        assert_eq!(
            render_linked(&events, &links),
            r#"<tei-pb><a class="datei-link-entity" href="/e"></a></tei-pb>"#
        );
    }
}
