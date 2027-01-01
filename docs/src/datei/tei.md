# The TEI DaTEI Relies On

DaTEI reads an edition by TEI P5 for what its encoding means and for its
defaults, and TEI is a reference, never a gate
(`areas/access/datei/CONTEXT.md`, "TEI is a reference, never a gate"). This
page lists the TEI rules DaTEI relies on, where the Guidelines state each, and
where DaTEI deviates. [`whitespace.md`](whitespace.md) holds the gap model that
results and worked encodings.

## XML whitespace

TEI P5 §1.3.1.1.6, "XML Whitespace"
(<https://tei-c.org/release/doc/tei-p5-doc/en/html/ST.html#STGAxs>), decides
by an element's content model:

- in **mixed** content, whitespace is normalised to one space, and dropped
  right after a start tag and right before an end tag; a line break with
  indentation between two child elements is one space;
- in **element-only** content, whitespace between the children has no
  meaning and is discarded.

DaTEI applies both at load ([`whitespace.md`](whitespace.md), "TEI's model at
load").

### Content models

An element's content model is on its specification page,
`ref-<element>.html` under <https://tei-c.org/release/doc/tei-p5-doc/en/html/>,
for example `ref-choice.html`. DaTEI reads it from a table,
`areas/access/datei/core/resources/tei-content-models.json`. It holds the
class of every element of every TEI P5 release with a compiled specification, `mixed`, `element-only` or
`empty`, derived from the releases' `p5subset.xml` (one compiled specification
per release) and generated, not edited by hand. An element takes its class
from the latest release that defines it, so an element a later release removed
keeps its class (`a_removed_element_keeps_its_class`).

How the lookup combines the table with the operator's classes is in
[`whitespace.md`](whitespace.md), "Precedence".

### Deviation: word boundaries in element-only content

TEI discards the whitespace between the children of an element-only element.
DaTEI records a Boundary gap between the children, with or without
whitespace in the source: the words part for search, labels and snippets,
unless the search profile marks the element's inner whitespace as formatting
(the default profile does for `choice`, `subst` and `app`), and the reading
text prints nothing there. See [`whitespace.md`](whitespace.md),
"What the read model records".

## `xml:space`

The `xml:space` attribute is defined by the XML Recommendation
(<https://www.w3.org/TR/xml/#sec-white-space>, §2.10): `preserve` applies to
the element and its descendants until a descendant says `default`. TEI P5
§1.3.1.1.6 states that `xml:space="preserve"` makes every whitespace character
significant. DaTEI honours it by default; the switch is documented in
[`whitespace.md`](whitespace.md), "`xml:space`".

### Deviation: one space per run

Under `preserve`, DaTEI keeps every gap that holds whitespace in the source
(both edges, and the gaps in element-only content), but reduces each run of
spaces, tabs and line breaks to one space. TEI keeps the run itself.

## Word and punctuation attributes

Under the default configuration, load spacing reads one of these attributes,
`break="no"` on `pb` and `cb`. Otherwise DaTEI spaces by the whitespace model
alone, so what an attribute states about attachment does not change a gap:

- `break="no"` on a member of `att.breaking`, such as `lb`, `pb`, `cb`
  (<https://tei-c.org/release/doc/tei-p5-doc/en/html/ref-att.breaking.html>):
  TEI states that the element does not end a word, "irrespective of the presence
  of any adjacent whitespace". Load therefore leaves no space around a `pb` or
  `cb` with it in mixed content. An `lb` prints a line break, and keeps its
  spaces.
- `pre` on `pc` (<https://tei-c.org/release/doc/tei-p5-doc/en/html/ref-pc.html>):
  TEI states that it "indicates whether this punctuation mark precedes or
  follows the unit it delimits", for example an opening quotation mark.
- `join` on `w` and `pc`, and `force` on `pc`
  (<https://tei-c.org/release/doc/tei-p5-doc/en/html/ref-w.html>,
  <https://tei-c.org/release/doc/tei-p5-doc/en/html/ref-pc.html>): TEI states
  how a token attaches to its neighbours.

Whitespace next to any other such element is a space or none as encoded. A
spacing override can select the attributes
(`[[project.whitespace_config.override]]`, for example
`selector = "tei-lb[data-break=\"no\"]"`), and decides over the default for `pb`
and `cb` too; see [`whitespace.md`](whitespace.md), "The configuration". The
default search profile joins the tokens at an `lb`, `pb` or `cb` with
`break="no"` or inside a `w`, whatever whitespace is beside it
([`search-index.md`](search-index.md)).
