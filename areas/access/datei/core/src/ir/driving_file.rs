//! Driving-file loader — TEI Guidelines §17.5 alignment model.
//!
//! A driving file is a declared TEI artefact that states which nodes to
//! assemble into a fixed structure: which of them align across sources,
//! which stand alone, in what order, under what labels. Parallel
//! witnesses are the shape that names most of the vocabulary here, and
//! the one the corpora exercise, but nothing in the format is specific
//! to it.
//!
//! It is not display content and is not stored in `nodes`; it is
//! parsed here and loaded into its own `driven_*` tables (`ir::schema`).
//!
//! Format:
//!
//! ```xml
//! <teiHeader>
//!   <sourceDesc>
//!     <listWit>
//!       <witness xml:id="w1553">…</witness>
//!     </listWit>
//!   </sourceDesc>
//! </teiHeader>
//! …
//! <standOff>
//!   <seg><anchor xml:id="nil"/></seg>
//!   <linkGrp type="alignment" xml:id="GEN.1" n="Genesis 1"
//!            domains="#w1553 #w1611">
//!     <ptr xml:id="GEN.1.hdr" type="header" target="1553.xml#GEN.1.hdr"/>
//!     <link xml:id="GEN.1.1" target="1553.xml#GEN.1.1 1611.xml#GEN.1.1"/>
//!   </linkGrp>
//! </standOff>
//! ```
//!
//! A `<linkGrp>` holds two kinds of declaration. A `<link>` says N
//! nodes *correspond*, and the one contract the format makes is its:
//! the position of a `@target` entry matters, 1:1 with the
//! `<linkGrp>`'s `@domains`. [`load`] enforces that at load time by
//! rejecting any `<link>` whose target count does not match its
//! `<linkGrp>`'s domain count.
//!
//! A `<ptr>` *assembles* one node instead — a shared header, a note,
//! metadata standing for every column at once. It corresponds to
//! nothing, so it is not positional and has no arity to check.
//! `driven_alignment.kind` records which of the two declared each one.
//!
//! `<standOff>` frames the sample above because that is where a
//! generator puts its windows, but [`load`] searches the whole document
//! for `<linkGrp>`: the wrapper is convention, not a requirement.
//!
//! Parsed with **roxmltree**, not `quick_xml`: a driving file is small
//! and loading it needs random access across `<listWit>` and
//! `<standOff>` (the same reason `crate::odd::parser` uses roxmltree
//! for ODD files).
//!
//! This module does not itself resolve `driven_cell.pointer_text` into
//! `nodes.id`. [`load`] calls
//! [`super::driving_file_resolve::resolve`] once loading finishes, so
//! every cell carries a fresh `node_id` / `unresolved_reason` by the
//! time `load` returns — but the resolve pass lives in its own module
//! (`driving_file_resolve.rs`) because it re-runs independently
//! whenever the corpus changes underneath an already-loaded driving
//! file (see that module's doc for why re-resolution must be
//! idempotent and order-independent of load).

use roxmltree::{Document, Node, NS_XML_URI};

/// Counts of what one [`load`] call wrote, plus what it skipped, for an
/// operator-visible report. Deliberately small: a caller building a
/// richer report reads the loaded rows back through [`get_registry`]
/// and the `driven_*` tables directly.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoadReport {
    pub windows: u64,
    /// `@domains` entries stored, summed across windows — one per
    /// `driven_column` row. Not the width of the axis: `@domains` is
    /// declared per window, so two windows naming the same two
    /// witnesses contribute four. The operator-facing figure is the
    /// distinct count, which `driving_file_report` reads back.
    pub columns: u64,
    pub rows: u64,
    pub cells: u64,
    /// Constructs the load could not store, and why. The load is
    /// permissive — a file that declares one unusable window still
    /// yields the rest — but a silent skip would let a malformed file
    /// look complete, so every one is named here for the operator.
    pub skipped: Vec<SkippedConstruct>,
}

/// One construct a [`load`] could not store, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedConstruct {
    /// The element's qualified name as the file spells it — `"link"`,
    /// `"witness"`, or whatever unexpected name a `<linkGrp>` child
    /// carried. Owned rather than `&'static str` because an
    /// [`SkipReason::UnexpectedChild`] names an element this loader
    /// does not know, so the name comes from the document.
    pub element: String,
    /// The enclosing window's id, when the skip was inside one. `None`
    /// for a `<linkGrp>`, which has no enclosing window, and for a
    /// `<witness>`, which is declared outside every window.
    pub window_id: Option<String>,
    /// Why it could not be stored.
    pub reason: SkipReason,
}

/// Why a construct was skipped. A closed set: the operator report
/// groups by it, so a free-text reason would break grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// No `@xml:id`, so no routing id — the window or alignment could
    /// not be paged or cited even if it were stored, and a `<witness>`
    /// could not name a column.
    NoXmlId,
    /// A `<linkGrp>` child this loader does not read. The driving
    /// file's shape is da-tei's own: `<link>` and `<ptr>` are what a
    /// window is built from, and anything else contributes nothing.
    /// Reported rather than dropped because the enclosing `<linkGrp>`
    /// is stored before its children are walked, so a window whose
    /// children are all unread would otherwise page as legitimately
    /// empty.
    UnexpectedChild,
    /// The enclosing `<linkGrp>` could not be stored, so this child had
    /// no window to belong to. Not a fault of the child itself — it is
    /// named so the declared counts and the report agree.
    WindowNotStored,
}

impl SkipReason {
    pub fn as_str(self) -> &'static str {
        match self {
            SkipReason::NoXmlId => "no @xml:id",
            SkipReason::UnexpectedChild => "not a <link> or <ptr>",
            SkipReason::WindowNotStored => "its <linkGrp> was not stored",
        }
    }

    /// The inverse of [`as_str`](Self::as_str), for reading a stored
    /// skip back.
    ///
    /// Every variant is listed, so adding one without giving it a label
    /// here is a compile error rather than a row that silently reads
    /// back as a different reason. `None` for a string no variant
    /// claims — only reachable from a row written by another build,
    /// which a schema bump already rules out.
    pub fn from_label(s: &str) -> Option<Self> {
        [
            SkipReason::NoXmlId,
            SkipReason::UnexpectedChild,
            SkipReason::WindowNotStored,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == s)
    }
}

/// A view's driving-file registry row, as loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrivingFileRow {
    pub original_path: String,
    pub content_hash: String,
    pub loaded_at: String,
    /// The declaration this load replaced. `None` on a first load.
    pub previous: Option<PreviousDeclaration>,
}

/// What a re-load replaced, for the operator to compare against.
///
/// The comparison that matters is not "did the load succeed" but "did
/// it declare what I meant": a regeneration that dropped 800 windows
/// succeeds, and is only visible as a delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviousDeclaration {
    /// The replaced file's content hash. Equal to the current one
    /// means the same bytes were loaded twice — the generator did not
    /// regenerate, which is worth saying plainly.
    pub content_hash: String,
    pub loaded_at: String,
    pub windows: i64,
    pub columns: i64,
    pub rows: i64,
    pub cells: i64,
}

pub fn xml_id<'a, 'input>(node: Node<'a, 'input>) -> Option<&'a str> {
    node.attribute((NS_XML_URI, "id"))
}

/// An element's name as the driving file spells it, prefix included.
///
/// A report that named only the local part would print `link` for a
/// `<foo:link>`, so an operator reading it could not tell which element
/// in their file it meant.
///
/// Note what this does *not* do: element matching here is by local name
/// in any namespace (`has_tag_name`), so a `<foo:link>` inside a
/// `<linkGrp>` is read as an ordinary `<link>` and never reaches a skip
/// at all. Namespace strictness is a separate question from naming what
/// was skipped.
pub fn qualified_name(node: Node<'_, '_>) -> String {
    let name = node.tag_name().name();
    match node.lookup_prefix(node.tag_name().namespace().unwrap_or_default()) {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{name}"),
        _ => name.to_string(),
    }
}

/// One `<witness>` element as standalone XML.
///
/// The element's own source text carries no namespace declaration an
/// ancestor made, so a driving file writing `<tei:witness>` with
/// `xmlns:tei` on `<TEI>` yields a slice with an unbound prefix. Since
/// elements are matched by local name in any namespace, that file is a
/// shape this loader accepts, and its declaration has to survive being
/// read on its own.
///
/// The bindings in scope at the witness are re-declared on a wrapping
/// element, leaving the witness's own text byte-exact inside it.
pub fn standalone_declaration(doc: &Document<'_>, witness: Node<'_, '_>) -> String {
    let source = &doc.input_text()[witness.range()];
    let bindings: String = witness
        .namespaces()
        .map(|ns| match ns.name() {
            Some(prefix) => format!(" xmlns:{prefix}=\"{}\"", ns.uri()),
            None => format!(" xmlns=\"{}\"", ns.uri()),
        })
        .collect();
    if bindings.is_empty() {
        return source.to_string();
    }
    format!("<declaration{bindings}>{source}</declaration>")
}

/// Strip a leading `#` from a `@domains` entry or a `#nil`-style
/// target, as TEI's pointer syntax requires for a same-document
/// fragment reference. A driving file's `@domains` entries and the
/// `#nil` absence marker are always same-document; cross-file targets
/// (`1553.xml#GEN.1.1`) never carry a leading `#` in the first
/// place, so this only ever strips the marker's own prefix.
pub fn strip_hash(s: &str) -> &str {
    s.strip_prefix('#').unwrap_or(s)
}
