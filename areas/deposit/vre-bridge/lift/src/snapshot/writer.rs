//! The deterministic writer (§1): every quad rendered to its N-Quads line, the
//! lines kept sorted and unique; the caller writes them where it needs them.

use std::fmt::Write as _;
use std::io::{self, Write};

use oxigraph::model::{GraphNameRef, Literal, NamedNode, NamedNodeRef, NamedOrBlankNodeRef, QuadRef, TermRef};

use super::vocab;
use crate::guard::AccessRights;
use crate::model::nn;

/// The snapshot: every quad as its N-Quads line, sorted bytewise and
/// deduplicated by [`finish`](Self::finish) (§1). The line bytes are oxrdf's
/// `Display`, stable only under the pinned oxrdf version.
///
/// Each line is a `Box<str>` of exactly its length, kept in one `Vec` and sorted
/// once at the end: less memory than a sorted set of `String`s, with no spare
/// capacity per line and no tree nodes.
#[derive(Debug)]
pub struct Snapshot {
    graph: NamedNode,
    /// In the order put until `finish`, then sorted and unique.
    lines: Vec<Box<str>>,
    /// Where `put` renders a line before copying it into `lines`.
    line: String,
}

/// The one data classification the bridge writes.
const UNCLASSIFIED: &str = "unclassified";

impl Snapshot {
    pub(crate) fn new(graph: NamedNode) -> Snapshot {
        Snapshot { graph, lines: Vec::new(), line: String::new() }
    }

    pub(crate) fn put<'a>(&mut self, s: NamedNodeRef<'a>, p: NamedNodeRef<'a>, o: impl Into<TermRef<'a>>) {
        // A struct literal, not `QuadRef::new`: its `Into` bounds would pin every
        // part to `'a`, which the graph borrowed from `self` does not live for.
        let q = QuadRef {
            subject: NamedOrBlankNodeRef::NamedNode(s),
            predicate: p,
            object: o.into(),
            graph_name: GraphNameRef::NamedNode(self.graph.as_ref()),
        };
        self.line.clear();
        // Writing into a `String` fails only when a `Display` impl does; oxrdf's never do.
        let _ = write!(self.line, "{q} .");
        self.lines.push(Box::from(self.line.as_str()));
    }

    /// Sorts the lines bytewise and drops repeated ones; `build` calls it once
    /// every line is put.
    pub(crate) fn finish(&mut self) {
        self.lines.sort_unstable();
        self.lines.dedup();
        self.lines.shrink_to_fit();
    }

    /// `dao:accessRights` and `dao:dataClassification` of a resource or
    /// representation node (§2, §8).
    pub(crate) fn put_rights(&mut self, s: NamedNodeRef<'_>, rights: AccessRights) {
        let access = Literal::new_simple_literal(rights.as_str());
        let classification = Literal::new_simple_literal(UNCLASSIFIED);
        self.put(s, nn(vocab::DAO_ACCESS_RIGHTS).as_ref(), &access);
        self.put(s, nn(vocab::DAO_DATA_CLASSIFICATION).as_ref(), &classification);
    }

    /// The number of lines; a repeated line counts once only after [`finish`](Self::finish).
    pub(crate) fn len(&self) -> usize {
        self.lines.len()
    }

    /// The number of bytes [`write_to`](Self::write_to) writes.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.lines.iter().map(|line| line.len() as u64 + 1).sum()
    }

    /// Every line, sorted, each ended by `\n`.
    pub fn write_to(&self, w: &mut dyn Write) -> io::Result<()> {
        self.lines.iter().try_for_each(|l| writeln!(w, "{l}"))
    }

    /// The bytes [`write_to`](Self::write_to) writes, as a [`Read`](io::Read) that
    /// copies them out of the lines as it is read, so that they are never all in
    /// memory a second time.
    pub fn reader(&self) -> impl io::Read + '_ {
        Reader { lines: self.lines.iter(), rest: &[], newline: false }
    }
}

/// [`Snapshot::reader`]: the rest of the current line, then its `\n`, then the next line.
struct Reader<'a> {
    lines: std::slice::Iter<'a, Box<str>>,
    rest: &'a [u8],
    newline: bool,
}

impl io::Read for Reader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        while n < buf.len() {
            if !self.rest.is_empty() {
                let k = self.rest.len().min(buf.len() - n);
                buf[n..n + k].copy_from_slice(&self.rest[..k]);
                self.rest = &self.rest[k..];
                n += k;
            } else if self.newline {
                buf[n] = b'\n';
                self.newline = false;
                n += 1;
            } else if let Some(line) = self.lines.next() {
                self.rest = line.as_bytes();
                self.newline = true;
            } else {
                break;
            }
        }
        Ok(n)
    }
}
