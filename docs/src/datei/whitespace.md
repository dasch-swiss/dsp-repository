# Whitespace

Load spaces an edition by TEI P5's whitespace model (Guidelines §1.3.1.1.6;
[`tei.md`](tei.md) states the TEI rules DaTEI relies on) and records the
result once, as gaps on the read model's nodes. The reading text, labels,
table values, search and snippets all read those gaps; "Who reads what" says
how each prints them. The project configuration can correct the model: per
element name, per `xml:space`, and per element selector.

Scope: project. Configured: the project configuration (`datei.toml`).
Takes effect: at load, the Rebuild's first step, which reads the project
part of the configuration before it loads the edition files.

## TEI's model at load

Load classifies each element by its content model:

- **element-only or empty** (its content model admits no text, or nothing at
  all): whitespace between its children is dropped;
- **mixed** (its content model admits text): every whitespace sequence,
  line breaks and tabs included, becomes one space, inside text runs and
  between elements alike, and a space at the element's start or end edge
  is dropped.

Text an edition writes into an element-only element is kept, trimmed at
its edges.

The class of a TEI element comes from the content-model table; an element
outside the TEI namespace, or one the table does not know, is mixed
([`tei.md`](tei.md), "Content models").

### `xml:space`

Inside an element with `xml:space="preserve"` (up to a descendant with
`xml:space="default"`) load keeps every gap that holds whitespace in the
source, both edges and the gaps between the children of an element-only
element included, and still reduces each sequence to one space. Another
value counts as `default`.

That each run prints as one space deviates from TEI
([`tei.md`](tei.md), "Deviation: one space per run").

### Precedence

Load decides a gap in this order, the later step winning: the element's
class, then TEI's model for that class, then `xml:space`, then the default for
a `pb` or `cb` with `break="no"` in mixed content (no space around it, by
att.breaking; [`tei.md`](tei.md), "Word and punctuation attributes"), then the
overrides. The class is one lookup (`content_model::is_element_only`): the
operator's class for the element's local name when the configuration names
one, else the table's.

## What DaTEI expects of the encoding

An edition is spaced as TEI P5 §1.3.1.1.6 reads it ([`tei.md`](tei.md)):

- whitespace between two child elements of a mixed element is one space, so
  a line break and indentation between `</w>` and `<pc>` inside `<p>`
  prints and is indexed as a space;
- whitespace next to text stays in the text, as one space;
- whitespace in element-only content is discarded, as TEI says; DaTEI still
  parts words there ([`tei.md`](tei.md), "Deviation: word boundaries in
  element-only content");
- whitespace at the start or end of mixed content is dropped.

A whitespace case is judged under the **Default configuration**; what it
leaves unset is listed in [Judging a Report](judging-a-report.md), "The
procedure", step 3.

## Encoding patterns the model makes visible

The encoded forms below are the edition's encoding to correct at the source;
DaTEI's code does not change for them
([`CONTEXT.md`](../../../areas/access/datei/CONTEXT.md), "A defect reproduces
with correct TEI and the default configuration").

Each pattern is spaced by the rules above and prints what the gaps say: a
Space gap prints one space, a Boundary gap nothing. Where a case of
`whitespace_follows_tei` (`areas/access/datei/store-build/tests/ir_whitespace_tei.rs`)
pins the load-time gap, its label is named.

### Whitespace between tags inside a word

Encoded:

```xml
<w>
  <hi rend="initial">k</hi>
  <expan>on<ex>un</ex>gr</expan>
</w>
```

`w` is mixed: the whitespace at its edges is dropped, and the line break
between `</hi>` and `<expan>` is a Space gap. DaTEI prints and indexes
*k onungr*, two tokens. (Case: "mixed content, whitespace between two tags".)

Corrected:

```xml
<w><hi rend="initial">k</hi><expan>on<ex>un</ex>gr</expan></w>
```

No gap: DaTEI prints and indexes *konungr*. (Case: "mixed content, no
whitespace between two tags".)

### A word space lost at an element edge

Encoded:

```xml
<p><w>orðum</w><hi rend="red"> <w>Ave</w></hi></p>
```

The space at the start of `hi` is at its edge, where mixed content drops it:
no gap, and DaTEI prints *orðumAve*. (Case: "mixed content, whitespace at the
start edge".) By the same rule, `<hi>word </hi>next` prints *wordnext*; no
case pins that form.

Corrected:

```xml
<p><w>orðum</w> <hi rend="red"><w>Ave</w></hi></p>
```

The space between `</w>` and `<hi>` is a Space gap: DaTEI prints *orðum Ave*.

### Whitespace around a `pc`

Encoded:

```xml
<p>
  <w>orðum</w>
  <pc>:</pc>
  <w>Ave</w>
</p>
```

`p` is mixed, so each line break between two elements is a Space gap: DaTEI
prints *orðum : Ave*. It does not read `@pre` ([`tei.md`](tei.md), "Word and
punctuation attributes"), so the same holds after a `pc` with `pre="true"`:

```xml
<pc>:</pc>
<pc pre="true">„</pc>
<w>Ave</w>
```

prints *: „ Ave*, a space on both sides of the opening mark. (Case: "mixed
content, whitespace between two tags".)

Corrected, for a convention with no space before the colon and none after
the opening mark:

```xml
<p><w>orðum</w><pc>:</pc> <pc pre="true">„</pc><w>Ave</w></p>
```

DaTEI prints *orðum: „Ave*. A convention that wants a space before the colon
keeps it in the encoding.

## Worked examples of correct TEI

### Indentation in element-only content

```xml
<w>þ<choice>
    <abbr><am><g ref="#bar"/></am></abbr>
    <expan><ex>en</ex></expan>
  </choice>na</w>
```

`choice` is element-only, so its indentation is no space: the Boundary gap
between `abbr` and `expan` prints nothing in the reading text, and the word
reads *þenna* at the form shown. (Case: "element-only content with
whitespace"; without indentation, "element-only content without whitespace".)

### At an element edge without parting words

```xml
<w>
  <choice><orig>maria</orig><reg>María</reg></choice>
</w>
```

The whitespace after `<w>` and before `</w>` is dropped. It parts no words,
since the spaces around the `w` do that. (Cases: "mixed content, whitespace
at the start edge", "mixed content, whitespace at the end edge".)

### Between words

```xml
<p>
  <w>komin</w>
  <w>af</w>
  <persName><w>María</w></persName>
</p>
```

Each line break between two words, or a word and an inline element, is a
Space gap: *komin af María*. Cleaning may shorten it to one space, never
remove it. (Cases: "mixed content, each gap reads its own whitespace";
`words_on_separate_lines_are_separated_by_a_space` pins the plain form.)

Whitespace next to text stays in the text as one space ("whitespace next to
text stays in the text", "text with whitespace at element edges").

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

A snippet shows the sequence a search matched, not the view's display, and
prints one space for each gap that is a word boundary in that sequence, a
Boundary gap included, where the reading text prints nothing. The gap between
the two forms of a `choice` is no boundary of either sequence under the default
search profile, so `„<choice><orig>Av</orig><reg>Alfa</reg></choice>` shows
`„Alfa`. Two words with no other gap between them are still shown apart.

The search profile's `inner_whitespace = "formatting"` makes the whitespace
directly inside its element no word boundary, not the whitespace inside its
descendants, and `trim` drops the boundary at its edges
([`search-index.md`](search-index.md), "Whitespace boundaries").

## A view's whitespace rules

A view's whitespace rules (`whitespace.rules`, configured in the
view's configuration) add a space after an
element in the reading text and its labels. A rule beside a gap that already
holds a space adds none. The rules read element names, attributes, load
markers and the printed text. The search index and snippets do not read them.

In a view that substitutes a realisation ([`realisation.md`](realisation.md),
"Substitution") they run after the substitution, so `unless_own_text` and
`unless_next` see the substituted text. The rules treat as absent every
element the substitution emptied (an empty attribute value) and every form the
selected level does not display ("Spacing around forms a level does not
display", below): their text counts for nothing in `unless_own_text`, the
next-sibling lookahead looks past them as it does past a `look_past` element,
and no rule adds a space after their end tag. For `w` `lb` an emptied `w` and
`w ","`, the first `w` sees `","` as its next sibling and the rule reads
`Naturwissenschaften,`. Labels apply the whitespace rules to the stored text,
without the substitution. A replaced element keeps its `ws_before`; its
`ws_trailing` goes with its content.

## Spacing around forms a level does not display

A realisation's forms stay in the page whatever level the request shows;
the view's CSS hides the ones the level leaves out
([`realisation.md`](realisation.md), "The level stamp"). The gaps around such
a form belong to a text it is not part of, so the spacing treats the form as
absent: it stays in the DOM and in the event stream, and the gaps around it
merge as if it were not there
(`areas/access/datei/core/src/processing/hidden_forms.rs`).

The forms not displayed are:

- a form child of a pair place that is not at the selected level (`rdg` when
  the level is `lem`), where the parent holds all the place's forms;
- an optional element at level `none`;
- everything inside such a form: nothing nested in it is looked at.

A value place contributes nothing here: substitution handles it. A realisation
that shows no level (none set, or `all`) leaves the spacing as recorded.

For each run of siblings that prints nothing and holds a form not displayed
(`<app><lem/><rdg>Y</rdg></app>` at level `lem` with `rdg` not displayed, or one
`<del/>` at `none`):

- spaces inside the run go;
- the gap around the run is the space events and the gap characters (space,
  tab, line feed, carriage return) at the edge of the neighbouring text or
  element, replaced by at most one space;
- a gap on both sides leaves one space;
- a gap on the left only goes when the run holds a shown element that prints
  nothing at the level (`<app><lem/><rdg>Y</rdg></app>` at `lem`: the space
  was that reading's separator), or when the text after it starts with
  punctuation that attaches leftwards; for a bare hidden element it stays;
- a gap on the right only stays;
- a gap inside the run only goes;
- a run at the start or end of its parent leaves the gap there as recorded,
  since the parent's own neighbours decide; except that a run opening its
  parent (also through nested parents each opening with it) before text that
  starts with attaching punctuation takes the gap before the parent with it.

Spaces inside a text node are only touched at its edge, where the text meets
the run; a space between two words of the node stays. A no-break space is
content and never a gap. Attaching punctuation is closing punctuation (the
Unicode close-punctuation class) and the terminal marks of Latin, CJK and
Arabic text; quotes are left out, since which side they close differs by
language, so a space before a quote is never dropped on that account.

The contract with the CSS: spacing counts the forms not displayed as absent
because the view hides them. A view that shows several forms of a realisation
selects `all`, which leaves the spacing as recorded.

Chunk labels read the stored text, as above, and a snippet shows the matched
token sequence ([`search-index.md`](search-index.md), "Snippets"); neither
reads the level a page shows.

## What the operator decides

- **The spacing of the loaded text**, in the project configuration: the
  `xml:space` switch, content models per element name, and overrides.
- **Extra word separation in the reading text and its labels**, per view:
  the whitespace rules.
- **Word boundaries in search**, in the search profile
  (`inner_whitespace = "formatting"`, `trim`).
