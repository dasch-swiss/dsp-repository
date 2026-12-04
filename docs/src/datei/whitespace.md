# Whitespace

Load spaces an edition by TEI P5's whitespace model (Guidelines §1.3.1.1.6)
and records the result once, as gaps on the read model's nodes. Every part
that reads text reads those gaps, so the reading text, labels, table values, search and snippets
agree on where words part. No edition encodes everything by the model, so the
project configuration corrects it: per element name, per `xml:space`, and
per element selector.

Scope: project. Configured: the project configuration (`datei.toml`).
Takes effect: at load, the Rebuild's first step, which reads the project
part of the configuration before it loads the edition files.

## TEI's model at load

Load classifies each element by its content model:

- **element-only** (its content model admits no text, or nothing at all):
  whitespace between its children is dropped;
- **mixed** (its content model admits text): every whitespace sequence,
  line breaks and tabs included, becomes one space, inside text runs and
  between elements alike, and a space at the element's start or end edge
  is dropped.

Text an edition writes into an element-only element is kept, trimmed at
its edges.

The class of a TEI element comes from
`areas/access/datei/core/resources/tei-content-models.json`: every element of
every TEI P5 release (1.2.0 to 4.12.0), each with the class of the latest
release that defines it, the release it takes the class from and every
release that defines it, written from the releases' `p5subset.xml` by a
generator kept with the Configurator (dsp-incubator);
`areas/access/datei/core/src/ir/content_model.rs` reads it. An element outside
the TEI namespace, or one the table does not know, is mixed.

### `xml:space`

Inside an element with `xml:space="preserve"` (up to a descendant with
`xml:space="default"`) load keeps every gap that holds whitespace in the
source, both edges and the gaps between the children of an element-only
element included, and still reduces each sequence to one space. Another
value counts as `default`.

### Precedence

Load decides a gap in this order, the later step winning: the content
model (the operator's per-name class before the table's), TEI's model,
`xml:space`, the overrides.

## The configuration

```toml
[project.whitespace_config]
honour_xml_space = true            # default; false treats xml:space as a plain attribute

[project.whitespace_config.content_model]
bibl = "element-only"              # or "mixed"; by local name, in any namespace

[[project.whitespace_config.override]]
selector = "tei-w"                 # the selector subset the view's whitespace rules use
at = "before"                      # "before", "after" or "around"
space = false                      # a space, or none
pattern = "^[.,;:!?]{1,3}$"        # optional

[[project.whitespace_config.override]]
selector = "tei-quote"
move_edges_out = true
```

It is stored as `project_meta.whitespace_config_json`.

An override decides the gaps `at` the elements its selector matches,
whatever the steps before gave them. A `pattern` limits it to the matching
text: for `before`, the element's own text; for `after`, the text up to the
next tag. Empty text matches no pattern. `move_edges_out` moves a space at
the element's start edge to before it and one at its end edge to after it,
instead of dropping them. Where two overrides decide the same gap, the more
specific selector wins, and no space wins between equally specific ones.
`areas/access/datei/store-build/src/ir/spacing.rs` resolves them after a file's
elements are read.

## What the read model records

Whitespace next to text stays in the text node, as one space. Whitespace
between two tags is a gap, recorded on `nodes` as a `Gap`
(`areas/access/datei/core/src/ir/types.rs`):

- `ws_before`: the gap before the node, in its parent's content;
- `ws_trailing`: the gap before an element's end tag, after its last child.

| Value | Meaning |
|---|---|
| `0` None | no gap |
| `1` Space | one space |
| `2` Boundary | between two children of an element-only element: words part, nothing prints |

Each file records the configuration it was loaded under
(`source_files.whitespace_config_json`).

## Who reads what

| Part | A Space gap | A Boundary gap |
|---|---|---|
| Reading text, in every printer (`areas/access/datei/web/src/viewer/`) | one space | nothing; the view's CSS supplies separators |
| Labels and sort keys from element text, table values (`query::element_text_run`, `query::subtree_events`) | one space | one space |
| Search index (`ir::search_strings`) and result-set labels (`search_query::sets`) | a word boundary | a word boundary |
| Snippets (`search_query::snippets`) | one space | one space |

A unit prints the gaps it holds: not the gap before its first node, and an
element's `ws_trailing` only in the unit holding its end tag.

The search profile's `inner_whitespace = "formatting"` makes the gaps
inside its element no word boundary, and `trim` drops the boundary at its
edges ([`search-index.md`](search-index.md), "Whitespace boundaries").

## A view's whitespace rules

A view's whitespace rules (`whitespace.rules`, configured in the
Configurator, dsp-incubator) add a space after an
element in the reading text and its labels. A rule beside a gap that already
holds a space adds none. The rules read element names, attributes, load
markers and the printed text.

In a view with a `text.from_attribute` rule ([`viewer.md`](viewer.md), "Text
from an attribute") they run after the substitution, so `unless_own_text` and
`unless_next` see the substituted text. The next-sibling lookahead looks past
an element the substitution emptied (an empty attribute value), as it does
past a `look_past` element: for `w` `lb` an emptied `w` and `w ","`, the first
`w` sees `","` as its next sibling and the rule reads `Naturwissenschaften,`.
Labels apply the whitespace rules to the stored text, without the
substitution. A replaced element keeps its `ws_before`; its `ws_trailing`
goes with its content.

## What the operator decides

- **The spacing of the loaded text**, in the project configuration: the
  `xml:space` switch, content models per element name, and overrides.
- **Extra word separation in the reading text and its labels**, per view:
  the whitespace rules.
- **Word boundaries in search**, in the search profile
  (`inner_whitespace = "formatting"`, `trim`).
