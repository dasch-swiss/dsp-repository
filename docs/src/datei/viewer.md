# The Viewer — the read model→HTML render surface

The viewer (`areas/access/datei/web/src/viewer/`, with the read side in
`areas/access/datei/store/src/viewer/`) is the **one** place read model→HTML
rendering lives. The presenter renders through it, and so does the
[preview](../../../areas/access/datei/CONTEXT.md), so their HTML **cannot diverge** —
there is no second renderer. The layer rules are in
[`architecture.md`](architecture.md).

---

## The render contract

Every TEI element renders to a `<tei-{name}>` custom element — including
elements with no visual role such as `<TEI>` and `<text>`. Behaviours are
**never** mapped to semantic HTML elements.

```
<head behaviour="heading">   →   <tei-head data-behaviour="heading">   (NOT <h1>)
```

Every TEI attribute renders to a `data-{attr}` attribute, so a reading page
wraps the edition body in `div.edition` with `data-ignore`: Datastar, which
every presenter page loads, leaves that subtree alone and reads no
`data-ref`, `data-style` or other TEI attribute as its own.

`tei-` names TEI elements only: `tei-{name}` is a TEI element and
`tei-x-{name}` a foreign-namespace element. Every class, custom element and
CSS custom property DaTEI emits into the edition on its own account is
`datei-{group}…`, one second word per group, and the groups share no word.
Components hold real HTML inside (`datei-link` holds an `<a>`). The prefixes
are built in `areas/access/datei/core/src/prefix.rs` (`TEI_PREFIX`,
`DATEI_PREFIX`).

| Group | Names | Emitted by |
|---|---|---|
| marker | `datei-no-{attr}`, `datei-behaviour-{name}`, `datei-level-{n}` | load, from the ODD-derived conflict map |
| label | `<datei-label class="datei-label">` | the label generator |
| link | `datei-link`, `datei-link-current`, `datei-link-entity`, `datei-link-back`, `datei-link-number`, `datei-link-content`, `datei-link-external`, `datei-link-sign`, `datei-link-trigger`, `datei-link-popover`, `<datei-link-marker>` | the link slot, the unit-link entries, entity links, back-links, reference links, links out of the edition, signs, the button and popover of a reference or back-link with several destinations, and their entry markers |
| highlight | `datei-highlight` | the render of a requested node (`?at=`) |
| search | `datei-search-hit`, `datei-search-hit-approximate` | the search marks in a reading render |
| grid | `datei-grid`, `datei-grid-cell`, `datei-grid-cell-r{R}-c{C}` | page-setup layout |
| popover | `datei-popover`, `datei-popover-head`, `datei-popover-label`, `datei-popover-close`, `datei-popover-body` | the frame, head row, heading and close button of a popover slot, and its content below the head row |
| slot | `datei-slot-{name}` | the elements of an operator's slot |
| iiif-image | `datei-iiif-image`, `datei-iiif-image-label`, `datei-iiif-image-viewer-{name}` and `datei-iiif-image-viewer-{name}-{n}` (`id`s), `datei-iiif-image-fallback`, `datei-iiif-image-links` | an element's group of thumbnails or links and a link's visually hidden image label ([images.md](images.md), "Thumbnails and links"); a view's viewer's `<image-viewer>` and its no-JavaScript fallback ([images.md](images.md), "Viewers") |
| driven | `datei-driven`, `datei-driven-head`, `datei-driven-col-head`, `datei-driven-body`, `datei-driven-col`, `datei-driven-cell`, `datei-driven-band-{band}`, `datei-driven-cell-{band}-{n}`, `datei-driven-columns*`, `--datei-driven-col`, `--datei-driven-columns` | the driven-grid printer and its column control |
| table | `datei-table`, `datei-table-{name}`, `datei-table-row…`, `datei-table-cell…`, `datei-table-empty`, `datei-table-branch` | DaTEI Tables; the table names `empty` and `branch`, and `row` and `cell` as a name or its first word (`row-x`, `cell-1-2`), are reserved, so a table's class never equals a part's |
| theme | `--datei-theme-{name}` (`--datei-theme-person-color`, `--datei-theme-link-color`, …) | the theme variables of the default and DaSCH theme CSS |

`data-*` attributes are TEI attribute mirrors (`data-{attr}`) and DaTEI's
functional attributes (`data-ms-*`, `data-behaviour`, `data-hidden-slots`, …).

Every element node carries its **durable id** as the HTML `id` — the
citable identity a `?at=` URL names, read straight from `nodes.durable_id`
(built by `areas/access/datei/core/src/ir/durable_id.rs`; see
[`architecture.md`](architecture.md), "Every element carries a durable `id`"
and "The URL surface"). It is emitted first on the
tag, before `data-ns`/`data-xml-id`.

An `id` must be unique per page, but a page-setup grid renders one call per
cell and a `dom_equivalent` slot reopens the ancestor chain inside every
cell — so the same node is opened more than once. The `id` is therefore
emitted on the **first** render of a node per page only, which is also the
occurrence a bare `?at=` resolves to. `render_events_to_html_dedup` takes
the uniqueness set from the caller so `render_grid_cell_body` can share one
across the page.

A reading render can draw search marks (`render_html_for_chunk_with_links`):
a `MarkMap` names, per text node, ascending disjoint segments of its text in
Unicode scalar values. The emitter splits that node's text at them, escapes
each part and wraps every segment in `<mark class="datei-search-hit">`
(`datei-search-hit-approximate` added for a typo-tolerant hit). Every segment
carries its occurrence's id, which shares the page's uniqueness set: it sits on
the first segment the page draws, however many cells render the node and
whichever unit holds the rest of the occurrence. The requested occurrence's
mark with the id is focusable (`tabindex="-1"`) and `autofocus`. Text slots draw marks, and
a file-driven slot draws them in the text its cells' node parts paint
(`DtRenderCtx::marks`), in hidden columns too; without marks both render as
before, byte for byte.
`search_page::mark_map` builds the map from a landing's marks: overlapping
occurrences are split so each part is drawn once, for the earliest-listed
occurrence covering it.

A reading render can link entities (`render_html_for_chunk_with_links`,
`viewer::entity_links`). A view names, in `links.entities` (a JSON list of
element names), the elements whose pointer links to its register entity
([`registers.md`](registers.md)). Such an element links when every one of
its pointer edges leads to the same register entity, that entity's register
view holds it in a unit, and the surface links into that view; the element
then wraps its content in the link:

```html
<tei-persname id="…" data-ref="#FOLLEN"><a class="datei-link-entity" href="/keller/personen?at={id}#{id}">Follen</a></tei-persname>
```

The element keeps its parent, `id` and attributes; a selector on its
children sees the `<a>` between, as it sees a mark. An element inside a
link renders no link, nor does a node a table's `link` part paints. A
linked element reopened at the start of a split unit wraps the unit's
content up to its own end in its link. The
href lands on the entity (`?at=` and its `id` as fragment). Its base is
the surface's (`EntityLinks`): the presenter's `{base}/{shortcode}/{view}`,
linking only into the views it publishes, or the preview's
own address (`EntityLinks::preview`). A link into the painted view carries the
reading state (the carried query); one into another view
carries none. `EntityLinks::default()` addresses no surface. Text
slots, table node parts and file-driven cells all link (`EntityLinkCtx`,
built once per page, which keeps each target's entity and each entity's
link for the page's other cells).

A view can link references to their entries (`links.references`, a JSON list
of reference rows, parsed by `processing::references`; the reference context
in `viewer::reference_links` builds the page's links, placing entries through
`viewer::destinations`). A row holds a `selector` (the bounded `tei-` subset
of the whitespace rules), the entry lookup (`pointer`: the reference's
pointer targets; or `id_rule`: a regex on its `xml:id`, its first match
replaced by the replacement, the result looked up as an `xml:id` in the
reference's own file), the link form (`number` at `start` or `end` of the
element, `content`, or `sign` at `start` or `end` with its `text`, required,
and its accessible `label`) and an optional back-link (`back_link`: `at`
`start` or `end`, the visible `text` and the accessible `label`, both
required) and an optional `condition`. The four text fields are templates
(`processing::link_text`), read from the link's **host**: the entry for a
back-link, the reference for a sign. `{@qname}` is the host's attribute
`qname` as loaded (`{@xml:id}` the value `data-xml-id` carries), `{n}` the
entry's number (back-link fields only), and `{{` and `}}` a literal brace; a
substituted value is never read again. A placeholder without a value (no
number, or an attribute absent or empty) is dropped with the space of the
field's text right before it, or, when it starts the field, the one right
after it, so `Back to note {@n}` reads `Back to note` and `{n} back` reads
`back`. Any other brace, and `{n}` in a sign field, is refused when the rows
are compiled, naming the row and the field. The `condition` is a DaTEI
condition in the reference context, validated when the rows are compiled,
which refuses an invalid one, stored ones included: such a render fails
naming the row.
An element's candidates are the rows whose selector matches it, in row order;
the first that holds for one of its destinations decides it, with the
destinations it holds for alone, and no other row takes the rest. A row
without a condition holds for every destination; a row with one holds for a
destination when the condition does with the element as its node and the
destination's node as its entry (none for an external destination), and a
row without destinations is tested once without an entry. The condition reads
the request's parameters (with the resolved toggle states), and `chunk.index`
and `file.name` on a chunk. An element no row decides is no reference: no
link, number, sign, popover or back-link. Both
lookups place what they yield alike: a node the page shows in a text cell (a
footnote slot's cell, hidden or not, or another text cell the grid places)
is a destination on the page (`#{id}`); any other node is one destination
per view of the surface whose units hold it (`{base}?at={id}{carried}#{id}`,
the reading state carried only into the painted view, as entity links); an
`http`, `https` or `mailto` target is an external destination; any other
target is none, and identical URLs count once. The surface is the entity
links' (`LinkSurface`): the presenter links into the views it publishes, the
preview into every view, and a render without a surface links
only destinations on the page and external ones. A reference links to its one
destination, opens a popover listing several, and with none gets no link.

A footnote slot is a text slot with a keep-only ref flag
(`keep_only_targets_of_chunk_refs` or `keep_only_sources_linking_to_chunk`).
A page holds an entry when the entry's element opens in a footnote slot's
cell, hidden slots included; a reference whose one destination is not a held
entry has no number, and a `number` row links its content instead. The
page's text cells are all read, hidden ones too, because a number depends on
entries held by cells that may not render. The references that number
entries and link back to the page are the elements of the non-footnote
text-slot cells in grid order (row by row, left to right), then in text
order; a reference inside a footnote slot's cell links too, numbered only
when its entry already is. A table's `node` part and a file-driven cell
link their references too, through the same context, numbered only when
their entry already is; a node a table's `link` part paints is text inside
that link. One node is one reference wherever it renders. Entries are
numbered `1..` per unit in the order their first numbered reference occurs,
one number per entry however many references point at it.

```html
<tei-ref><a class="datei-link-number" role="doc-noteref" href="#fn1">1</a>…</tei-ref>
<tei-ref><a class="datei-link-content" href="#fn1">…</a></tei-ref>
```

The first is a number link, the second a content link to an entry on the
page; there `href` is the entry's id, percent-encoded, as a fragment. A
start number sits before the element's content, so before a start label; an
end number after it, so after an end label. A number inside another link is
plain text, and a content link inside another link adds no `<a>`. A content
or sign link out of the edition adds `datei-link-external`, and a web
address opens in a new tab (`target="_blank" rel="noopener noreferrer"`). A
reference link replaces an entity link on the same element. The entry a link
landed on matches `:target`, the CSS hook for it; the presenter fades that
highlight's background to transparent after 2s, whatever colour the edition
gives it (a search hit fades its outline instead, see `search-index.md`). A
content link puts an `<a>` between the element and its children, so a child
selector allows for it. Numbers and links are serialiser output, not text,
so marks do not touch them.

A reference with several destinations, unless its row links a sign, wraps
its content in a button that opens a native popover written right after it,
listing each destination as a link (`viewer::destinations::popover_entries`):

```html
<tei-ref><button type="button" class="datei-link-trigger" popovertarget="datei-link-popover-1">…</button><span popover class="datei-link-popover" id="datei-link-popover-1"><a href="/keller/briefe?at={id}#{id}">Briefe: Brief 12</a><a class="datei-link-external" href="https://…" target="_blank" rel="noopener noreferrer">https://…</a></span></tei-ref>
```

The button's content is the element's content, its accessible name; a link
inside it renders as text, and inside another link the element renders its
content alone. The popover is phrasing content, so it may sit in running
text, and opens and closes without script. Its id is the first
`datei-link-popover-{n}` the page has not emitted, so each popover on a page
has its own however often a cell paints. Entries are labelled and sorted as
`viewer::destinations::popover_entries` documents: `view label: unit label`,
shortened to the unit label when every destination is in the painted view,
to the view label for a unit without a label, with the unit's position
in parentheses where two entries in different units would otherwise read
the same, and entries that still read the same, in one unit, each with
their ordinal among them in node order, which is document order within
a file, after a space (`Briefe (3) 1`,
`Briefe (3) 2`, `Briefe: Brief 12 1`); links
out of the edition, labelled by their URL, come last, with
`datei-link-external` and, for a web address, a new tab. A destination on
the page is an entry like any other, placed in the painted view's unit.

A `sign` row leaves the element's content unlinked and writes the sign's
text at its edge, where a number sits: a link to the one destination, or a
button opening the popover of several, the popover right after the button.
A sign whose text renders empty (or whitespace only) is not written, and the
content stays unlinked. A label that renders non-empty is the accessible
name; inside another link the sign is its text alone:

```html
<tei-ptr><a class="datei-link-sign" href="#fn1" aria-label="Note">*</a></tei-ptr>
<tei-ref>…<button type="button" class="datei-link-trigger datei-link-sign" popovertarget="datei-link-popover-1" aria-label="Go">→</button><span popover class="datei-link-popover" id="datei-link-popover-1">…</span></tei-ref>
```

A view's styles are seeded with the `reference-links` group of Layer-2 rules
(`edited_css_seed::seed_reference_link_rows`): the arrow `→` in a content link or trigger
with no content of its own (an empty `<ptr/>`), the trigger reset to read as
inline text in the browser's link look (`LinkText`, underlined, a pointer
cursor; the focus outline stays the browser's), the popover anchored below
its trigger, the implicit anchor of a `popovertarget` invoker
(`position-area`, flipping at the viewport's edge through
`position-try-fallbacks`), and one popover entry per line. They are
ordinary rules, each selector in `:where()`, so an operator's rule for the
same markup wins.

With reference rows, a footnote slot's cell (`processing::entry_order`)
lists its numbered entries in number order, not source order. An entry is
a held element with no held element around it; each sits inside its own
reopened ancestor chain, so a container holding several entries (a
`<noteGrp>`, a `<listApp>`) is repeated around each one and a descendant
selector such as `tei-notegrp tei-note` still matches. Each entry's start
tag is followed by its number:

```html
<tei-notegrp><tei-note id="fn2"><datei-link-marker>2</datei-link-marker>…</tei-note></tei-notegrp>
```

The marker `<datei-link-marker>n</datei-link-marker>` is written in
every text-slot rendering of the entry; the `id` only on the first on the page.
A held entry is **reached** when an active reference of the unit leads to
it, under a row of any link form (number, content or sign); a reference is
active for an entry when its deciding row kept the pair to that entry.
Reached entries without a number follow the numbered ones in source order,
each in its reopened chain, whatever `unreached_entries` says. A held entry
that references of the unit lead to only through pairs no deciding row kept
(a condition dropped the pair, or no row decides the reference in the
current toggle states) is not rendered. The slot's `unreached_entries`
applies only to held entries no reference of the unit leads to: `show`
lists them after the reached ones in source order, `hide` leaves them out.
A reference leads to an entry when one of its candidate rows' lookups
yields it; for a reference a row decides, only that row's lookup counts.
The references that reach entries are those of the unit's text cells,
the same ones that number entries, hidden ones included; references in
footnote cells, table node parts and file-driven cells link but neither
number nor reach. So a slot the reader hides keeps the numbers and
markers of the active references. Only entries are emitted, not the container
content between them. Whitespace rules apply after the reordering, so an entry is spaced
by its neighbours in the new order.

A held entry links back to its **first reference whose row declares a
`back_link` and whose cell the grid places**, in reference order, among the
references whose one destination it is, so the back-link points at an
element shown on the page. Any other element the page shows in a text cell
links back to every element referring to it under a row that declares a
`back_link` (`viewer::back_links::referrers`): the inverse of the row's
lookup, an element whose resolved pointer tokens lead to the entry, or an
element of the entry's file whose `id_rule` names it, other than the entry
itself. A referrer the unit holds (in its text cells, or within its chunk,
or in its files for a unit over the whole view) refers as the unit decides
it as a reference: under its deciding row, to the entries whose pairs that
row kept, and an element no row decides refers to none. Any other referrer
is decided per element, as its own unit decides it as a reference: the
rows whose selector matches it are tried in row order, and the first that
holds for one of its own pairs (the referrer and each entry its lookup
yields; a row yielding none is tested once without an entry) decides. The
referrer counts when that row declares a `back_link`, its lookup yields the
entry and its condition holds for that pair. The referrers are placed like destinations, on the page as `#{id}`
and elsewhere in each view of the surface whose units hold them, and such a
referrer is decided at each destination in the state the reader arrives in:
in another unit of the painted view the request's current toggle states, in
another view that view's toggles in their default states. A referrer
outside the unit reads its own file name and milestones in its condition,
and `chunk.index` has no value for it. A
destination whose referrer does not count is dropped, and the entry takes
the `back_link` of the deciding row of its first remaining referrer in load
order. One destination is a back-link, several a button opening their popover,
labelled and sorted as a reference's.

An `id_rule` of the shape `^<literal>(.+)$` (or `(.*)`) with replacement `$1` is read by the ids `<literal><entry id>` in each entry file; any other `id_rule` reads the entry files' named elements.

A back-link is written in every text-slot rendering of the entry:

```html
<tei-note id="fn1"><datei-link-marker>1</datei-link-marker>…<a class="datei-link-back" role="doc-backlink" href="#r1" aria-label="Back to note 1">↩</a></tei-note>
<tei-p>…<button type="button" class="datei-link-trigger datei-link-back" popovertarget="datei-link-popover-1" aria-label="Back">↩</button><span popover class="datei-link-popover" id="datei-link-popover-1">…</span></tei-p>
```

On the page, `href` is the reference's id, percent-encoded, as a fragment,
so it lands on the reference's first rendering on the page, which then
matches `:target`. Its `text` and `label` render from the entry with its
number, so `Back to note {n}` reads `Back to note 1`, and `Back to note`
for an entry without a number. A back-link whose text renders empty (or
whitespace only) is not written; one whose label renders empty has no
`aria-label`. A start back-link
follows the number marker and precedes the element's own link; at the end,
the element writes its own `</a>`, then its end number, then the back-link,
then its closing tag. A back-link is written only outside another link. It
is serialiser output, so marks do not touch it.

A grid item an operator marked hideable is left out of the render while its
slot is named by the request's `?hide-slot=` (`viewer::hidden::HiddenNames`); items
that are not hideable always render. `div.datei-grid` then carries
`data-hidden-slots`, the hidden slots' names separated by spaces, and the
remaining cells keep their placement.

A slot a view lists in `view.popover_slots` (a JSON list of slot names) is
not placed in the grid. Its content renders once, after `div.datei-grid`, in
`div[popover]#slot-popover-{slot}` (the name percent-encoded), on the presenter
and in the preview alike. Such a slot, when hideable, gets a
`button.slot-popover[type=button][popovertarget]` carrying its toggle label
(`slot_toggles::popover_buttons`) instead of a show/hide submit button in the
slot form; `?hide-slot=` naming it has no effect. Each popover is a
`div.datei-popover[role=dialog][tabindex="-1"]` (a click in its text focuses it,
not the reading text around it, whose arrow keys would turn the unit) that
opens with a head row repeating its button's label (`span.datei-popover-label`, which the popover's
`aria-labelledby` names; a slot without a toggle label shows its name) and a
`button.datei-popover-close` that hides it (`popovertarget`,
`popovertargetaction="hide"`); the slot's content follows in
`div.datei-popover-body`, which scrolls while the head row stays. The
presenter's header search popover and the search help use the same head row
and body, so every chrome popover reads alike.

Every TEI attribute is preserved verbatim as `data-{name}`. Nothing is lost:

```xml
<date when="1834-08-08" cert="high">8. August</date>
```
```html
<tei-date data-when="1834-08-08" data-cert="high" data-behaviour="inline">8. August</tei-date>
```

Semantics live in CSS, which targets the `tei-{name}` elements and their
`data-*` attributes:

```css
tei-head                          { display: block; font-weight: bold; }
tei-head[data-type="main"]        { font-size: 1.5em; }
tei-head[data-behaviour="heading"]{ /* optional behaviour-based styling */ }
```

**Text from an attribute.** Substitution of a value place
([`realisation.md`](realisation.md), "Substitution"): a view shows an
element's attribute in place of its text where a realisation names the element
and attribute as a value place, the view opts in (`view.realisation`,
`{ "<name>": { "level": "<attribute>", "substitute": true } }`;
`areas/access/datei/core/src/processing/substitution.rs`) and the selected
level, from a toggle option, the view or the project, is that attribute. For
an element such a place names that carries the attribute,
`RealisationRender::apply` replaces the text and the text-bearing inline
markup with one `RenderEvent::Text` holding the value; an empty value leaves no
text. The milestones `lb`, `pb`, `cb`, `milestone` and `gb`, and `anchor`,
`note` and `ptr`, labels and images stay after the value. The
element's tag and its `data-*` attributes stay, and it names the realisation,
the level and the replaced text. The `Text` carries the node id of the first
text node it replaced, which is the id search hit marks key on
([`search-index.md`](search-index.md), "Landing").

The pass runs on the event stream before the whitespace rules, in
`finish_cell` (text slots and grid cells) and in the part rendering of
`dt_printer` (table slots, band cells and file-driven cells), so every cell
kind shows the value. Parts that read the source text
keep it: labels and sort keys from element text, fields, the finder and
link values.

**Whitespace rules.** Text is printed as the read model holds it, with one space
at each gap load recorded as a space ([`whitespace.md`](whitespace.md)); a
view adds further spaces through its whitespace rules (`view_config` key
`whitespace.rules`, a JSON list; `areas/access/datei/core/src/processing/whitespace.rs`). A rule
names an element by the value-variant selector subset (`after`) and may
carry `unless_own_text` (a regex), `unless_next` (a list of conditions on the next sibling, each a
`selector` and/or a `text` regex) and `look_past` (element names skipped
when finding that sibling, shared by all conditions of the rule):

```json
[{ "after": "tei-w",
   "unless_next": [
     { "selector": "tei-pc", "text": "^[.,;:!?)\\]]" },
     { "selector": "tei-ptr" },
     { "selector": "tei-anchor[data-type=\"variant\"]" }
   ],
   "look_past": ["anchor", "ptr"] }]
```

`apply_whitespace_rules` runs over the event stream as the last step before
serialisation, in `finish_cell` (text slots and grid cells) and
`paint_node_part` (table slots and file-driven cells), after filtering,
pruning, milestone stamping and the realisation substitution, so it
decides on the rendered text ([`whitespace.md`](whitespace.md)); elements a
substitution emptied and forms the selected level does not display are absent
to it ([`whitespace.md`](whitespace.md), "Spacing around forms a level does not
display"). It inserts a `RenderEvent::Space`, written
as a bare `" "`, directly after an element's end tag when at least one rule
matching the element is not suppressed and no whitespace is printed on
either side of the gap already. Printed text is `Text` and `LabelInsert`.

- `unless_own_text` holds when the regex matches the element's printed text
  (across nested elements).
- `unless_next` looks at the first item after the end tag at the same
  depth, skipping whitespace-only text and whole `look_past` subtrees, and
  suppresses the space when any of its conditions holds; an empty list
  never suppresses. For an element, a condition's `selector` must match it
  and its `text` the element's printed text (both when both are set); for
  text, a condition holds only when it has a `text` regex and no
  `selector`, and the regex matches. A parent end tag or the end of the
  stream is no sibling, so the space is inserted.
- Elements are not descended into: in `<w>x</w><hi><w>y</w></hi>` the
  sibling of the first `w` is `hi`. A space after a last child sits inside
  its parent, so `<hi><w>x</w></hi><w>y</w>` prints `x y`.
- Content the view's CSS hides counts as printed text, except the forms the
  selected level does not display and the elements a substitution emptied;
  those are absent ([`whitespace.md`](whitespace.md), "Spacing around forms a
  level does not display").

**A split chunk is the source tree reconstructed over its range.** When a
chunk is split (e.g. at `<pb>`), the elements still open at its start are
reopened, every element closes where the source closes it, and an element
is emitted only where a leaf of it lies in the range
([`milestones.md`](milestones.md) §3). Descendant CSS selectors therefore
match across the split, and every element sits under its source parent. A
slot with `dom_equivalent` reopens the chain around every chunk it
renders; for the first chunk (root == file root) the chain is empty.

**Slot ancestor reopening — `dom_equivalent`, a per-slot default.** In the
page-setup grid path, each slot picks an element (its *picker root*) to
render into a cell. The slot's `dom_equivalent` flag (schema
`DEFAULT 1`, on when a slot is created) controls how much of the picker's
context comes with it:

- **on (default)** — reopen the ancestor chain around the picked subtree,
  so the cell renders the element inside its natural wrappers (`<tei-tei>`,
  `<tei-text>`, …). A picker that is itself a wrapping ancestor reopens the
  elements between it and the chunk root, but never above the picker — that
  would leak the slot's scope out of its cell.
- **off** — render only the bare picked subtree, no wrappers.

The slot class (`datei-slot-{token}`) follows from this: with
`dom_equivalent`, every element the cell opens carries it, the reopened
chain included; without it, only elements inside the picker subtree do,
carried-in milestone elements included when they lie inside it.

It is a styling/selection convenience per slot, not a global guarantee:
turn it off when a cell should show the element alone. Implemented by the
`slot.dom_equivalent` branch in `render_grid_cell_body`.

---

## Slot kinds

A page-setup slot carries a `kind`, and `render_grid_cell_body` branches on
it right after the slot is resolved:

- **`text`** — the picker path described above: resolve the picker root,
  apply ref filters, clamp to the chunk, reopen the ancestor chain per
  `dom_equivalent`, render the subtree. Every element with a leaf in the
  picked range reaches the DOM; CSS decides what shows. Inside a chunk the
  picker considers only elements present in the chunk — a leaf of theirs
  lies in it; ancestors of the chunk root qualify the same way.
- **`file_driven`** — the **driven-grid printer** (`driven_printer.rs`), on a
  `file_driven` view. The slot names nothing: the window it paints is
  the one the driving file declared at the reading position, and the
  columns are the view's axis. Until band definitions are configured it
  paints the default — one band, every column rendering its aligned
  node — which is what an alignment means without further instruction.
  A file-driven view is defined by its columns standing side by side,
  and the printer emits no styling — so the layout arrives as **seeded Layer-2
  rows** (`edited_css_seed::seed_file_driven_layout_rows`), written when
  a driving file loads and sized to the view's axis. They are ordinary
  editable rules: visible in the view's edited styles, overwritable, deletable. A
  rule baked into the printer would hide the default; seeding keeps the
  project in charge.
- **`table`** — the **DaTEI Table printer** (`dt_printer.rs`). The slot
  names a table definition (`dt_tables`, `dt_rows`, `dt_cells`); the
  printer resolves that table's scope at the current reading position,
  scans it once, and paints only what a row matches. Content no row
  matches is not emitted at all — the inverse of the picker path. A
  `table` slot with no definition bound renders an empty cell.

A view's interactive image viewers are not slots: they are view
configuration (`view.image_viewers`), shown in the chrome beside the text
or in a modal ([images.md](images.md), "Viewers").

The printer's own contract:

- **All rows fire.** Every row is tested against every candidate node
  and every match fires; there is no first-match-wins. Firings are
  ordered `(file sort_index, doc_order, row_index)`, so row position in
  the table is the tiebreak for one node — reordering rows reorders the
  output. Nested matches paint their content more than once.
- **Scope** is the table's file set ∩ its containment-path subtrees,
  intersected with the current chunk's **route-map range** when the
  table restricts to the current chunk (`dt_scope.rs`). The route-map
  range, not the chunk root's `subtree_end`: a milestone-split chunk is
  rooted at an empty element. In a restricted table of a `split` view a
  candidate fires in every unit it is present in (a leaf of it lies in the
  unit), not only where its start tag is: the elements opened before the
  unit that run into it, inside the table's containment span, fire first.
- **Emission** is neutral `div`/`span` containers whose own classes are
  `datei-table`, `datei-table-row-{token}` and `datei-table-cell-{token}-{n}` — never `tei-*`,
  never `data-*`. The cell index is the definition index, so a cell
  whose guard fails leaves no class behind rather than renumbering. A
  cell with an empty value still paints an empty, stylable cell; the
  table container is emitted whenever the table guard passes.
- **Row levels make an outline.** A table whose rows all have a level
  renders as an outline: each firing nests under the closest earlier
  firing of a lower level; a firing with none is top-level, and a level
  jump nests directly. A branch renders `<div class="datei-table-branch">` holding
  its row (the row and its cells carry ids, unique on the page) beside a `<details>` whose `<summary>` is only
  the disclosure control, labelled by the row's cells through `aria-labelledby` (their ids,
  space-separated), with the children inside. A leaf renders as a row. A table without
  levels renders flat. The current entries are the painted firings whose
  unit link resolves to the displayed unit; their links (a `datei-link`
  whose href has a `unit_link`) carry `aria-current="page"` and the class
  `datei-link-current`. In an outline whose displayed unit holds no entry,
  the current entry is the last painted firing that resolves to the
  closest earlier unit, the section the unit belongs to; its unit link
  carries `aria-current="location"` and the same class. The branches holding a
  current entry render open. A table shown in the view's panel
  (`panel.table`) renders each other branch's disclosure as a link
  (`a.datei-table-toggle`, `aria-expanded`) to the same unit with that
  branch opened or closed, its children only when open. The link reaches
  under the branch's row, so a click anywhere on the row toggles the branch;
  a link inside the row stays its own. Its accessible name is
  `entries_of` of the project's labels before the row's cells
  ("Entries of A"). A branch's key in
  `toc-open` is its row's node durable id (stable across units), else
  `r{index}`, which counts painted rows and so can shift in a table
  restricted to the unit. A branch holding
  a current entry is open with no toggle. With the panel's fast filter
  (`panel.filter_label`, `toc-q`, see [`toc.md`](toc.md)), a row is
  matched by its painted cells' text, tags dropped and character
  references decoded, after the rows are applied, so a prepared table and
  a live one narrow alike.
- **Prepared rows.** Painting a table runs in two steps: preparing its rows
  (the scope, the firings, each row's cells and its unit position) and
  applying the page's current entry, carried reading state and panel groups
  to them. The presenter applies rows the Rebuild's last step prepared
  (`nav_prepared_*`, written by
  `areas/access/datei/store-build/src/viewer/nav_prepare.rs`); the
  preview and the file-driven grid paint live. Both give the
  same page. A prepared row
  holds its cells' markup with the carried reading state, the project's
  root and the current-link attributes as markers; a node part's entity
  links are painted at preparation, since their targets are the same on
  every page. A table stays live when its conditions read a query
  parameter, when it paints the same rows in every unit but reads the
  unit's chunk or file, when it is restricted to the current chunk in a
  view that does not step through chunks, and when a level other than `text`
  is reachable for a declared realisation in its view, substituting or not:
  the view's level, else the project's, or a level any toggle option of the
  view binds. Such a table hides and spaces forms by the level the request's
  toggles hold, so it cannot be prepared once. A table restricted to the current
  chunk is prepared per unit. The prepared rows are used while the fingerprint
  of their inputs is current: the engine version, the registers, the bound
  images, the declared realisations (the `realisations` part: the project's
  `[[project.realisation]]` list as stored, levels included), the published
  views, and per view its configuration, tables, viewers, bound files, chunks
  and windows, and per file its content hash and path. A grid layout of entries is operator CSS on the row
  classes.
- **A `node` value part** renders the matched element's subtree through
  the shared emitter with the page's `emitted_ids` set and its load
  marker classes, so `data-behaviour` and element styling hold inside
  cells. `exclude` drops the named elements' subtrees. In a restricted
  table of a `split` view the node is reconstructed over the unit's range
  instead, as a text slot renders the unit: reopened from itself down when
  it began before the unit, cut at the unit's end.
- **An `iiif_image` value part** paints the images governing the matched
  node as thumbnails or links, each able to show its image in a viewer of
  the view ([images.md](images.md), "Thumbnails and links").
- **A value part's own class.** Every part but `node`, `link`,
  `unit_link` and `iiif_image` may declare one, and the part's output is then wrapped in a
  `<span>` carrying it — how a verse reference is told apart from the
  verse beside it. The name is the operator's, so it is the one class in
  a cell that the printer does not derive. `node` declares none, because
  its content arrives with the element's own `tei-*` wrappers; `link`
  declares none, because it emits its own `datei-link` element; `unit_link`
  declares none, because it prints a URL, typically inside a link's href;
  `iiif_image` puts the class of its spec on its own group.

  Declaring the class does not write a rule for it. The operator adds
  that to the edited stylesheet as they would any other, and a class
  with no rule paints nothing. Where a rule lives is the CSS layer
  model's.
- **A `durable_id` value part** paints the matched node's durable id as
  text (optional class, like the other parts).
- **A `unit_link` value part** renders the relative URL
  `?at={durable id}`, percent-encoded, which opens the unit at its top. The
  preview and the presenter both resolve it to the unit of the view
  holding the node, so both surfaces paint the same table. It renders
  empty for a node in no unit of the view and in a band cell of a driven
  view. It is typically a link's `href`. A table resolves its unit links
  in one batch per render (`cross_view::unit_positions_for_nodes`), when
  its definition has a `unit_link` part. The render context carries the
  displayed unit's `position` (also the `chunk.index` binding).
  The URL carries the request's hidden slots and columns (`CarriedQuery`)
  in the same canonical form as Prev/Next, as in `?at={id}&hide-slot=seiten`.
  A link that should land on the node itself adds the fragment in its
  `href`: a `text` part `#` and a `durable_id` part after the `unit_link`.
- **A `link` value part** renders
  `<datei-link><a href="…" [target="…" rel="noopener noreferrer"] [title="…"]>text</a></datei-link>`.
  Its `href`, `text`, `target` and `title` are each a list of value parts;
  `text` renders as cell HTML, the other three as plain text (a `node` part
  contributes its text content). An `href` is kept only when the `url` crate
  parses it as http, https or mailto, or as a relative reference resolving
  to the page's own host (relative path, query, `#fragment`); any other
  scheme, an obfuscated scheme or a network-path `//host` renders the text
  inside `<datei-link>` without the `<a>`. Empty text shows the href; an empty
  href leaves no anchor. A link cannot contain a link: applying the
  configuration refuses it. The element `id` a `#durable-id` fragment
  targets stays with the node's own paint; nodes inside a link's fields
  are painted without one.

## The driven-grid printer

`driven_printer.rs` paints one window of a `file_driven` view: the view's
column axis across, the driving file's declared alignments down. It
shares
the condition language, the value parts and the painting machinery
(`node_bindings`, `paint_cell_value`, `paint_node_part`) with the
DaTEI Table printer, and emits neutral containers of the same kind:
`datei-driven-band-{token}` and `datei-driven-cell-{token}-{n}` classes on each
cell.

Three things differ, all following from the grid being a grid:

- **A column is never dropped.** A cell's guard decides its *content*,
  never its presence, and a column this window does not declare paints
  empty. The sequential printer does the opposite — a false cell guard
  emits nothing and the cells after it move up — which is safe there
  because a row stands alone. Here the columns are an axis shared with
  every other row and window, so a hole has to stay a hole.
- **There is no discovery.** The driving file already said which nodes
  align, so a row fires once rather than being matched against
  candidates. Ordering is the artefact's: `window_idx`, then
  `alignment_idx`,
  then the row definition's own order.
- **The markup is column-major.** A window's body is one `datei-driven-col`
  per window column, holding that column's cells in alignment order; each
  cell carries its band's class and its alignment's `data-alignment`,
  since it has no band wrapper to inherit them from. A column is one
  contiguous run, so whether the witnesses line up band by band or flow
  side by side is the stylesheet's decision. The seeded layout
  (`edited_css_seed::seed_file_driven_layout_rows`) lines them up —
  `.datei-driven-col { display: contents; }` hands every cell to the
  `.datei-driven-body` grid, one pin rule puts each cell in its column's track,
  and `dense` placement fills each track from the top. Editing the
  `.datei-driven-col` rule to `display: block;` lets each column flow on its
  own. Both rely on every band emitting every column.

  The request's `?hide=` (`viewer::hidden::HiddenNames`, read
  from `RequestParams`) is reading state, canonicalised once per request
  (the view axis's order, ids naming no column dropped); every link and
  control writes that form. The printer paints every column and every
  heading, so band guards and cell conditions still see each column of the
  window, and states the hiding in markup:

  | Column state | Meaning |
  |---|---|
  | `hidden` (bare attribute) on a `.datei-driven-col` and on its `.datei-driven-col-head` | the witness is hidden |
  | `style="--datei-driven-col: N"` on each visible `.datei-driven-col` | its 1-based rank among the visible columns |
  | `style="--datei-driven-columns: N"` on `.datei-driven` | the visible-column count |

  The seeded rules consume it: `:where(.datei-driven-col > .datei-driven-cell) {
  grid-column: var(--datei-driven-col, auto); }` pins a cell to its column's
  track; `.datei-driven-col[hidden], .datei-driven-col-head[hidden] { display: none
  !important; }` removes a hidden column and heading; and the body and
  heading-row track lists are `repeat(var(--datei-driven-columns), minmax(0,
  1fr))`, one equal track per visible column. The explicit list keeps
  `grid-column: 1 / -1` spanning the full width.

  The printer's `hidden` takes effect only through that seeded `[hidden]`
  rule: the seeded `.datei-driven-col` `display` beats the browser's default
  for `[hidden]`, so deleting the row shows hidden columns.

  **Carriers.** Every link that keeps the reader's selection writes the
  canonical `hide`, `hide-slot`, `pane`, `panel` and `toc-open` in its href: the presenter's
  Prev/Next window links and its TOC entries into the same view; the
  preview's Prev/Next, highlight dismiss and chunk select. The preview's
  chunk select keeps its server-built query suffix in `data-carry-query`.
  Every form that re-addresses the reading page carries `hide` as a hidden
  input, so submitting it keeps the hidden columns; the column control's
  forms set `hide` with their button instead. The scoped-search form goes
  to the search route and carries `hide`, `hide-slot`, `pane`, `panel`, `toc-open` and the
  non-default toggles as hidden inputs, as given in the URL; the unit
  route canonicalises them on landing. A link
  into another view carries none of them.

  A hidden column is still in the document: its cells are painted and
  claim their ids. Operator CSS therefore selects columns by
  `:not([hidden])` or `--datei-driven-col`, never by child position —
  `:first-child`, `:last-child` and `:nth-child()` count hidden columns
  too.

  **Edition header.** Every presenter page of an edition opens with the
  edition header: the edition's title linking to its start, the page's
  `h1` where the page sets it there, then the header's links in a
  `nav`. A project's `[[project.header]]` list (`ir::header`) gives the
  links in order. An entry names exactly one target, `view` (a
  published view's name) or `search = true`, and may carry a `label`,
  else the link shows the view's label or the search's name (`search` of
  the project's labels, below). The configuration
  check refuses an entry naming no target or two, an unknown or
  unpublished view, a blank label and a repeated target, naming
  the entry by position and target (`header entry 2: view "briefe"`).
  The presenter resolves the list once, when the project is loaded
  (`areas/access/datei/web/src/presenter/header_links.rs`), against what it serves: an entry whose view
  is not published or which names a search the edition lacks is left
  out. With no list the link is the search, when the edition has one. A
  link is `aria-current="page"` on the pages it stands for: a view link
  on the view's reading pages, the search link on the search pages. A header with no link has
  no `nav` and no menu button.

  **The project's labels.** The words of the presenter's own controls
  are English unless the project's `[project.ui_labels]` table
  (`ir::ui_labels`, stored as `project_meta.ui_labels_json`) sets them;
  each key it leaves out keeps its English default. The keys:
  `previous_unit`, `next_unit` (the unit navigation's arrows),
  `edition_text` (read before the unit's label as the name of the text),
  `back_to_results`, `open_panel`, `close_panel`, `search` (the header
  link, the search page's heading and submit button), `sort_by`,
  `ascending`, `descending`, `show_filters`, `filters_set`,
  `hide_filters`, `range_from`, `range_to`, `range_span` (`{low}`,
  `{high}`), `page_of` (`{number}`, `{count}`), `pages_of`,
  `previous_page`, `next_page` (each `{title}`) and `entries_of` (read
  before a table group's name on its toggle). A label in braces is a
  placeholder its key fills; the configuration check refuses a blank
  label, a placeholder the key does not take and an unknown key. The
  presenter reads the table once, when the project is loaded. The
  search's help and the finder's help popovers stay English.

  The links are one `nav#datei-site-nav`, a native popover, behind a
  `button.site-menu` that targets it. At 800px and below the button
  shows and opens the nav as a menu under the button, at its end edge
  (anchor positioning; a fixed offset where the browser lacks it), the
  current link marked, underlined in forced colours; Escape, a click outside and the return of focus come from the
  browser, and a `data-on:resize__window` attribute closes an open menu
  when the screen grows wider than 800px. Wider, the button is hidden
  and the nav sits inline, its popover styles and the global popover
  frame reset. A project's theme reaches them as the parts `header-nav`,
  `header-nav-link` and `header-menu` (the button); the `header-link-*`
  tokens colour the links in both forms, the `header-menu-*` tokens the
  open menu's surface, edge and current link.

  The presenter's reading page of a view shows the view's heading as its
  `h1`, in the edition header after the edition's title:
  `view.heading` (read through `view_config::resolve_view_heading`;
  blank is absent), else the view's label. The page's `<title>` and its
  unit navigation carry the unit's label. A view with a view-scoped
  search (`search.scoped_label`) shows its search form at the right of
  the edition header, after the header's links: a small input named `q`
  labelled by the scoped label, visually hidden, with no button; Enter
  submits (see [`search-index.md`](search-index.md)).

  The presenter's reading page keeps the edition header and its unit
  navigation (`.reading-top`, as wide as the header) in place and scrolls
  the reading body below them
  (`.reading-scroll`); on a narrow screen the whole page scrolls. The
  edition's `div.datei-grid` is at least as high as the reading area
  shows, less the edition's padding, so a short unit fills the screen
  without making it scroll; on a narrow screen it keeps its own height.
  With
  `view.page_width` = `page` (`full`, the default when absent; any other
  value is logged and read as `full`) the edition carries
  `data-page-width="page"` and the chrome stylesheet gives it the
  measure `--datei-page-measure` (860px: an A4 page, 794px at 96 dpi,
  plus the text's margin column), centred in the space beside the panel;
  on a narrow screen it keeps the full width. The width is the chrome's,
  never the edition CSS's. A view with an image pane sets the edition and
  the pane side by side in `div.datei-reading-split`, sharing the width
  ([images.md](images.md), "The image pane"). The unit
  navigation has four groups, each a `div` that takes no place when empty:
  `.nav-show` (the slots' show/hide form),
  `.nav-units` (Prev, the unit's label or the unit filter, Next; Prev and
  Next are the arrows ← and →, named by `previous_unit` and `next_unit` of
  the project's labels),
  `.nav-choices` (the column control and the reader toggles) and
  `.nav-info` (the popover slots' buttons, each leading with an
  information sign, then the image pane's show/hide form and the modal
  viewers' buttons).

  The edition's text sits in an element of its own,
  `section.reading-text#datei-reading-text`, which holds nothing of the
  chrome and is always named: `edition_text` of the project's labels, then
  the unit's label ("Edition text: Letter 3"). The Left and Right arrow
  keys act there: while the section itself has focus, they navigate to the
  URLs Prev and Next link to, which name the keys in `aria-keyshortcuts`.
  The section binds them with `data-on:keydown`, built by
  `shared_datastar::page_keys` as CPE's reader builds its own, and is a Tab
  stop (`tabindex="0"`), so a reader gives it focus with Tab or a click in
  the text. Focus on anything else leaves the arrows to what holds it: a
  link, a search hit or a slot's popover inside the text
  (`only_when_focused`; the popover carries `tabindex="-1"`, so a click in
  its text focuses it),
  the panel's filter, the unit filter, the image pane. A key does nothing
  when held down or with Shift, Ctrl, Alt or Meta (Alt+Left is the
  browser's Back). While the text can still scroll sideways in the key's
  direction the key scrolls it, and turns the unit at the edge.

  A page does not take focus on load, except one an arrow key led to: the
  key's URL carries `focus=datei-reading-text`, and only then is the
  section `autofocus`, so the next key acts there too. Where the reading
  page scrolls as a whole (a narrow viewport), that focus brings the start
  of the text to the top of the screen. A requested search hit keeps
  the page's one `autofocus`. An address with a `#fragment` makes the
  browser skip `autofocus`.

  With keyboard focus the section has the chrome's focus outline, inside
  its edge. Prev and Next are framed whenever the keys act, after a click
  too. At the first or last unit only the key with a unit to go to is
  bound; with no unit on either side the section is no Tab stop.

  Known limit: with the browser's caret browsing on, Left and Right in the
  focused text turn the unit instead of moving the caret. A script
  cannot detect that mode.

  With `view.unit_nav` = `hidden` (`shown`, the default when absent) the
  `.nav-units` group stays empty: the view's reading pages show no Prev,
  no Next and neither the unit's label nor the unit filter; the TOC, the
  panel and the finder still reach every unit. Any other value is refused
  when the configuration is applied (`apply_view` through
  `resolve_unit_nav`) and when the key is set.

  With `view.unit_select_label` set and at least two units, the
  presenter's unit navigation shows, between Prev and Next in place of
  the unit's label, the unit filter: a GET form to `{base}/{shortcode}/{view}`
  whose text input `unit`, labelled by `view.unit_select_label` (visually
  hidden), takes a unit's distinct label. A label used more than once is
  distinct from its second use on by its count, ` (2)`, ` (3)`. The input
  shows the current unit's label as its placeholder; Enter submits its
  form. The form carries the current position as `n` and the reading
  state as hidden inputs (the highlight and `hide` / `hide-slot` /
  `panel`). The view route resolves `unit` to its unit below `w` and `at`
  and above `n`; a label the view does not have, or none, keeps `n`.

  Focusing the input or typing in it (debounced) requests
  `GET {base}/{shortcode}/{view}/units?n=…&q=…`, the carried reading state
  riding in the URL, built by the presenter as a Datastar action, and
  patches the response, the unit links, into the empty
  `div#unit-select-list` under the input (`datastar-selector`, mode
  `inner`). The links are the view's units, in display order, whose
  distinct label contains `q` case-insensitively (all of them for a
  blank `q`), each styled as a TOC entry and carrying the reading state
  as the TOC's links do; the unit `n` is `toc-current` and
  `aria-current="page"`. No match gives an empty list. The route is 404
  for an unknown or unpublished project or view and for a view without
  the filter. The list shows while focus is in the form (`:focus-within`),
  so the links take Tab focus and clicks land; it is hidden when empty.

  A view with a finder or a panel TOC the reader can switch shows the
  panel as a drawer with its own handle, rail and, for two panels, tabs,
  each a link setting `panel` and keeping the rest of the reading state
  ([`toc.md`](toc.md), The panel).

  **The side panel.** Beside the edition text, in `.reading-body`, the
  reading page shows one panel: the view's finder
  (`details.finder-panel`, [`finder.md`](finder.md)) or its panel TOC
  (`details.toc-panel`), chosen by `panel`, else the finder, else the TOC. The reading page renders the panel's table only when the panel shown is the TOC; whether the view has one is read from `panel_table_state`.
  Each is a disclosure, closed above the text on a narrow screen and open
  beside it on a wide one. The reading state (`ReadingState`) writes
  every chrome link and form (Prev/Next, the unit filter, the TOC's links
  into the view, the toggles), carrying the finder's `find.*` parameters
  beside `hide`, `hide-slot`, `pane`, `panel` and `toc-open`; a link in the edition body
  carries the carried query alone.

  **Reader toggles.** A view's `view.toggles` define named choices as
  `datei-{name}` params. Their states are reading state: `CarriedQuery`
  resolves them from the request, carries each non-default state on every
  link and form into the same view (Prev/Next, the unit filter, the TOC's
  links into the view, links to a unit in the edition body), and never into
  another view. The resolved state is the request's `datei-{name}` value
  when it names one of the toggle's options, else the toggle's default; a
  checkbox toggle's default is `off`, its checked state the option's name.
  The presenter resolves the states before the render and hands the
  renderer the request params overlaid with them (`CarriedQuery::overlay`),
  so `param("datei-{name}")` in a condition returns the resolved state, in
  the default state as well as when the request carries no param. The
  overlay writes only the view's own toggles: every other key, a `datei-`
  param no toggle defines included, passes through unchanged and is never
  carried in a link. The preview resolves the same way.

  The presenter's unit navigation shows one GET form per toggle, after the
  unit navigation: a checkbox for a single-option toggle, a select
  otherwise. The control submits its form on change; the form names the
  control as `focus` in a hidden input, so the answering page autofocuses
  it. The form submits to the unit (`/chunk/{n}`, or the
  view root with `w` on a windowed view) and keeps the rest of the reading
  state, except the toggle's own param, in hidden inputs; an unchecked
  checkbox sends no param and so resolves to `off`. The edition wrapper
  (`.edition`, which holds the popover slots) carries every toggle's
  resolved state, defaults included, as `data-datei-toggle-{name}` so the
  edition's CSS can select on it. The preview shows the same
  controls and writes the same attributes on its content element;
  both wrappers come from
  `viewer::toggle_controls::with_toggle_state`.

  A toggle option may bind realisation levels (`levels`, by realisation name:
  `{"corrections": "sic"}`); while the option is chosen, those levels win over
  the view's and the project's. Where several active toggles bind one
  realisation, the toggle declared first decides, and the option `off` binds
  nothing ([`realisation.md`](realisation.md), "Which level a request shows").
  Binding a realisation or level the project does not declare is refused when
  the configuration is applied.

  The edition wrapper (and the TOC panel's own wrapper) also carries
  `data-datei-level-{realisation}="{level}"` for each realisation with a
  selected level, for the edition's CSS to select on. The level comes from
  the selected toggle option, else the view's `view.realisation`, else the
  project level; `all` stamps nothing. DaTEI hides no form itself: the CSS
  does. It is unrelated to the load-time marker class `datei-level-{n}`.

  A style row may be scoped to a toggle state: its selector is one leading
  `[data-datei-toggle-{name}="{state}"]`, whitespace, then an ordinary
  `tei-` selector. `name` must be a toggle of the view and `state` one of
  its options (`off` for a one-option toggle); the prefix occurs nowhere
  else in the selector. Applying the configuration refuses an unknown
  toggle or state with `InvalidConfig` (`validate_definitions`,
  `split_state_prefix`). Slot scoping keeps the prefix in
  front and rewrites only the selector after it.

  With a label configured, `viewer::column_control::render_column_control`
  renders the reader's control, placed beside Prev/Next on both
  surfaces (also on a one-window view): a `<details>` whose summary is the
  label and whose list holds one GET form per witness of the view axis. The
  form keeps the rest of the reading state in hidden inputs and a button
  labelled by the column heading sets `hide` to the canonical list with
  that witness toggled (every witness may be hidden); the button is
  `aria-pressed="true"` while its witness is shown. The button's id
  (`datei-driven-columns-opt-{witness}`, the witness percent-encoded and
  `-` escaped) travels as `focus`, so the page the server answers with opens
  the `<details>` and autofocuses that button. Hiding and showing a column
  is a request to the unit; the printer renders the hidden state.

  The view's **column flow** (*aligned* /
  *free-flowing*) is the body of that rule:
  `edited_css_seed::set_column_flow` writes it (through
  `pipeline::set_column_flow`; no Rebuild or server code calls either), and
  `column_flow` reads the choice back — neither when the rule
  holds anything else, since the columns then sit as the operator's own
  CSS says.

The columns come from `view.column_axis`
(`view_config::resolve_column_axis`, `areas/access/datei/store/src/ir/view_config.rs`):
`union` (the default — one axis for the view, the ordered union across
its windows) or `per_window` (each window only what it declares).
`@domains` is declared per window, so the two readings differ only for
a driving file whose windows name different column sets.

### The column headings

A grid of witnesses is unreadable without them: which column is which
is not recoverable from the text. The heading row belongs to the
window's columns, not to any alignment, so it is emitted once per
window rather than by a band — a band paints an alignment, and would
repeat the headings down the page. One heading per window column, in
axis order: under `per_window` a window shows only its own witnesses'
headings, and the n-th heading always names the n-th column.

A heading is read from the column's own `<witness>` declaration, stored
verbatim by the driving-file loader in `driven_column_meta.decl_json`.
Which part of that declaration names the column is the view's
`view.column_heading_generator` — an ordinary label generator, the same
kind and the same editor as a chunk label's. A view storing none uses a
default targeting the declaration's own `<abbr>`, so a project that
writes one needs no configuration; a project that writes
`<abbr type="siglum">` narrows the occurrence, and one that names its
columns by place changes the element.

The generator is resolved once per window and evaluated per column,
against the declaration read as a tree
(`areas/access/datei/core/src/ir/declaration_context.rs`) — the
element is matched by local name in any namespace, and its text is its
descendants' text, so markup inside it contributes what it says and not
how it is marked up. A generator that selects nothing leaves the column
named by its own id, so a column is never unlabelled.

### What a band guard can ask

A band definition's guard decides which alignments it paints. It is
evaluated once per alignment, and can test:

| | |
|---|---|
| `alignment.type` | what the driving file declared this alignment to be. Unbound when the file declared nothing, so a type guard is false on an untyped alignment rather than matching `""`. |
| `alignment.id`, `alignment.index`, `window.id` | the declared routing ids |
| `colName("wA")`, `colId("wA")` | what one column of this alignment holds |

`colName` is the escape hatch for a file that declares no types, and
for an alignment whose witnesses disagree about the encoding — a
header some witnesses mark `<head>` and others `<p>` is caught by
`colName("wA") == "head" || colName("wB") == "head"`. A column the
alignment does not declare, or one holding a declared absence,
answers `""`, so the guard reads false rather than erroring.

It is a function rather than a bare `wA.name` because a witness
`@xml:id` may contain `-` or `.`, which no identifier grammar
accepts; a binding that breaks on a legal id is worse than a slightly
longer one.

`node.*` stays unbound at band level: a band spans every column, so
there is no single node to name. At **cell** level `node.*` is that
cell's own node, and `column.id` / `column.index` answer too.

Several band definitions may fire on one alignment, in definition
order — a label band above a text band is two definitions guarded the
same way.
- **Expressions never error into the page.** Filters and conditions come
  from `crate::processing::dt_{filter,condition,value}`; a compile
  failure, an evaluation error, or a non-boolean condition result all
  mean "does not match" / "does not paint".
- **Relation tests read gathered facts.** `hasDescendant` /
  `hasAncestor` and their `…Token` forms read the attribute values of the
  named relatives, which `viewer::relation_facts` gathers in bulk, for
  the nodes a table row matched or a band cell points at (one indexed
  query per distinct call per gather), before the DaTEI Table printer
  evaluates its conditions and the driven printer its band cell
  conditions. Reference row conditions read the facts gathered the same
  way for their node and entry subjects, per render, before the rows
  decide. Element-name spellings are resolved once per render.

Relocation membership (`slot_relocation_membership`) is a picker-slot
concept — the rebuild pass considers `text` slots only.

## The seam: render over `&rusqlite::Connection`

Every render function takes a borrowed `&rusqlite::Connection`, never
`&IrDb`. That is what lets both database handles drive the identical
code:

- **Writable handle** (`IrDb`) — an `IrDb` opened for writing, which the Rebuild
  and tests use — passes its own
  connection to the free viewer functions.
- **Server** (read-only `ReadModel`) → lends a pooled connection via
  `ReadDb::with_read_conn` (`areas/access/datei/store/src/ir/readonly.rs`):
  `db.with_read_conn(|c| viewer::render_html_for_chunk(c, view_id, chunk_idx))`.

`IrDb` deliberately does **not** implement `ReadDb` — it wraps a `!Sync`
`rusqlite::Connection`, and a blanket impl would need a `Mutex` that
serialises reads and defeats WAL read-concurrency. The shared functions
bind on `&Connection`, so neither handle needs the trait.

## Equivalence guarantee

Because both handles call the same free functions over the same
persisted rows, byte-identical chunk-body HTML is guaranteed **by
construction**. `areas/access/datei/server/tests/renderer/viewer_handle_equivalence.rs` is the tripwire
that keeps it that way: it renders one chunk through `IrDb`, then —
after `db.close()` commits + WAL-checkpoints + drops the writer — opens
`ReadModel` and renders the same chunk, asserting the two strings are
identical. (The commit-then-open ordering matters: a `ReadModel`
connection opened before the writer commits would miss the writes under
WAL.)

## The presenter's base and how a host mounts it

Every URL the presenter writes starts with its **base** (`Base`,
`areas/access/datei/web/src/presenter/base.rs`): empty, or
`/segment(/segment)*` with no trailing slash, each segment a non-empty run of
RFC 3986 unreserved characters (`A-Za-z0-9-._~`) that is neither `.` nor `..`.
`access-server` mounts DaTEI at `DATEI_BASE` (`/datei`), which is never empty
there ([`operations.md`](operations.md)). The base is held by `ServeState`,
and every path the pages, header, stylesheet link and search links carry is
built from `ProjectRoot` (`{base}/{shortcode}/...`), never from a literal `/`;
`areas/access/datei/server/tests/presenter_urls_from_project_root.rs` scans
the sources for one.

`serve_router(state)` (`areas/access/datei/server/src/serve.rs`) returns a
`Router<S>` with every route registered **without** the base, and the host
nests it at the base (`Datei::router`, `areas/access/datei/server/src/lib.rs`).
The routes are listed once, in `routes()`; the table is in
[`architecture.md`](architecture.md), "Routes". The statics are under
`{base}/_static/`: the chrome stylesheet at `{base}/_static/style.css`, the
Datastar client every page loads at `{base}/_static/datastar.js` and the
bundled fonts at `{base}/_static/fonts/{file}`. There is no overview at
`{base}/`. Every path under the base is DaTEI's: what matches no route gets
DaTEI's 404 from the router's fallback, and the project gate wraps the routes
and the fallback alike. `areas/access/datei/server/tests/presenter_base.rs`
crawls the presenter under a base, checks that every link, form, script
`src`, image and stylesheet `url()` of every page, the scoped-search form's
submissions and its popover request resolve under the base and answer 200,
that every route of `serve::route_patterns()` is reached, and that a host
nests the router beside routes of its own.

## Chrome tokens

The presenter's own look (header, toolbars, panels, popovers and
search) is `areas/access/datei/server/src/serve/chrome.css`, served as
`{base}/_static/style.css`. Every chrome rule is scoped under `.chrome` (except the global
`[popover]` frame and its `::backdrop`, which the edition's popovers need as
well) and reads the `--datei-*` tokens its `:root` defines. The tokens, the
`data-datei-part` parts the chrome's markup carries, the cascade layers and
how a project's theme restyles the chrome are in the chrome contract,
`areas/access/datei/core/src/chrome_contract.rs`, with every token and part
(see [`architecture.md`](architecture.md), "Chrome and themes").

The tokens are defined on `:root`, so an edition's CSS may read them as well,
always with a fallback value (`var(--datei-primary, #4a5867)`): the chrome
never depends on an edition's CSS, and an edition's CSS never depends on the
chrome being loaded.

## Module map

| File | Role |
|------|------|
| `areas/access/datei/store/src/viewer/render.rs` | `render_unit_range` — a chunk's range, seeded with its reopened chain, → `UnitEvents` (events + `body_start` + `present`); under a kept set it reads only the rows it renders; `render_range` / `render_subtree` — the same walk with no chain. |
| `areas/access/datei/web/src/viewer/render_chunk.rs` | Entry points `render_html_for_chunk[_with_variants]`, `render_preview_fragment` (then the view's image viewers, whose ids carry the unit there); ancestor-chain reopening (see "The render contract" above); page-setup grid dispatch, incl. the per-slot-kind branch; the cell's slot and highlight classes are stamped here (`add_class`). |
| `areas/access/datei/store/src/viewer/slot_render.rs` | Page-setup per-cell picker resolution, ref filtering. |
| `areas/access/datei/web/src/viewer/dt_printer.rs` | The DaTEI Table printer — the rule-based painter behind a `Table`-kind slot (see "Slot kinds" below), plus `RequestParams`, the per-request query map its conditions read. |
| `areas/access/datei/web/src/viewer/iiif_image_viewer.rs` | A view's viewers for a unit (`render_image_viewers_for_chunk`): `<image-viewer>` over the unit's images, or the image the route selects, with its no-JavaScript fallback; `viewer_dom_id`, the id a viewer is addressed by. |
| `areas/access/datei/web/src/presenter/image_viewers.rs` | The reading screen's image pane, modal viewers and their controls; the preview fragment's viewers. |
| `areas/access/datei/web/src/viewer/driven_printer.rs` | The driven-grid printer — paints one window of a `file_driven` view over the shared painting machinery (see "The driven-grid printer" below). |
| `areas/access/datei/store/src/viewer/milestone_stamp.rs` | Render-time milestone attribute propagation (`data-ms-{kind}-{attr}`) + optional carry-in element. Runs on the unit's event stream (chain opens first) produced by `render_chunk.rs`, and on each node a table or band cell paints. Reads only `milestone_prop.*` view-config keys plus persisted read-model rows, and of those only the milestone occurrences around the rendered range (see [milestones.md](milestones.md) §6, "What a render reads"). |
| `areas/access/datei/web/src/viewer/highlight.rs` | `HighlightSpec` — the per-request selection + intent, and the `datei-highlight` marker token. Parses from a query-param map; matching is `ir::query::list_highlight_matches`. |
| `areas/access/datei/web/src/viewer/hidden.rs` | `HiddenNames` — a per-request list of hidden names: the `?hide=` witnesses a `file_driven` window marks `hidden` and the `?hide-slot=` hideable grid slots left out of the grid, each with its canonical form. |
| `areas/access/datei/web/src/viewer/carried_query.rs` | `CarriedQuery` — the reading state (`hide`, `hide-slot`, `pane`, `panel`, `toc-open`) carried on links, with the view's hideable slots: `to_query_suffix`, `for_view`, and `with_panel`. |
| `areas/access/datei/web/src/viewer/column_control.rs` | `render_column_control` — the reader's per-witness column toggle forms. |
| `areas/access/datei/web/src/viewer/slot_toggles.rs` | The show/hide controls: one button per hideable slot, in a form `#slot-toggles` that sets `?hide-slot=`. |
| `areas/access/datei/web/src/viewer/fonts_head.rs` | Pure `<head>` font-`<link>` emitter (`render_font_head(&[String], prefix)`). |
| `areas/access/datei/web/src/viewer/mod.rs` | Curated public API (`datei_web::viewer::*`). |

The HTML emitter itself is `processing::dom_generator_ir` (`datei-core`)
(`RenderEvent[]` → `tei-{name} data-{attr}` HTML) — pure over slices, so
it stays in `processing/`, as do the view-rule passes `whitespace.rs` and
`substitution.rs`. Read-side query helpers stay in
`ir::query` (`datei-store`, a shared read layer the build uses too);
the viewer imports them.

## What the viewer reads — and does not

- **Reads:** only the persisted read-model tables via `&Connection` — `route_map`,
  `chunk_orders` / `chunk_labels`, `driven_window` (a `file_driven` view's
  units; see [`display-units.md`](display-units.md)), `nodes`,
  `attributes`,
  `node_marker_classes`, `ref_edges`, page-setup
  tables, `view_config` (for the `milestone_prop.*` propagation keys
  read by `milestone_stamp.rs`, the `whitespace.rules` list, the `view.realisation` settings and the
  `links.entities` list, the `links.references` rows), `project_meta.registers_json` (the registers an
  entity link resolves through), and (for value-variants) the
  render-only
  `view_spec::materialize_value_variants` (`areas/access/datei/store/src/ir/view_spec.rs`).
  **No source XML** at render time (enforced by
  `areas/access/datei/store/tests/ir_no_xml_at_render.rs`).
- **Does not:** hold editing
  state, or depend on `axum`. The presenter's handlers
  (`areas/access/datei/server/src/serve.rs`) and the preview's wrap the
  viewer's output — they never alter the chunk-body HTML.

## Highlighting

A request can name nodes to mark, via the highlight query params on either
surface (`?elem=` / `?attr=` / `?attr-value=` / `?hi=`). Their reload and
fallback rules are in [`architecture.md`](architecture.md), "The URL surface"; this
section owns what a match *means* and how it is applied.

**Selection and intent are separate.** `elem` / `attr` / `attr-value`
say *what*; `hi` says *what to do with it*. `elem` carries the **TEI**
local name, matched case-insensitively: `nodes.element_name` keeps the
authored casing while the emitter lowercases irreversibly, so the TEI
name is the addressable form and `tei-persname` is not.

`attr` and `attr-value` are a selection only **as a pair**. `xml:id` is
not reachable through them — load stores it in `nodes.xml_id`, never in
`attributes`.

**It arrives as plain data.** `HighlightSpec` is an ordinary struct
passed alongside `value_variants`, so the seam above holds — the viewer
still takes only `&Connection` and knows nothing of `axum`. Each surface
parses its own params (`HighlightSpec::from_query_map`) and passes the
result in.

**Matching is server-side and per-cell**, over the cell's rendered
`Open`s that lie in the picker subtree (one bulk read, not a walk of the
whole subtree). A match falling outside every cell — a `teiHeader` target
when the slot picks `text` — renders **silently**: no marker, no
message.

**The marker merges into the slot-marker map.** The emitter takes a
single extra-marker map, and `add_class` in `render_chunk.rs` has already filled
it with the slot classes for every rendered element in the cell, so both writers append
(`.entry(id).or_default().push(…)`). An insert-if-vacant merge would drop
one of the two classes on every candidate node.
`areas/access/datei/server/tests/renderer/highlight_query_params.rs` pins a node carrying both.

The default style is a derived block in the composed stylesheet. It is a translucent fill with a thin edge
(`--datei-hit` / `--datei-hit-edge`, with fallbacks outside the presenter)
that fades to transparent after 2s and takes no space, so the layout never
shifts. Highlighting is **view state, not
configuration**: it never writes to `view_config` or any read-model table.

## Fonts

The adopted web-font list lives in the read model
(`project_meta.adopted_fonts_json`, via `IrDb::get/set_adopted_fonts`): family
names from the font catalog (`areas/access/datei/core/src/output/available_fonts_catalog.rs`).
A catalogued family is one of two kinds:

- **Bundled** — its woff2 faces are compiled into the binary
  (`areas/access/datei/core/src/output/bundled_fonts.rs`). The files, their
  SHA-256, sources and licences are in `areas/access/datei/core/resources/fonts/`
  and its `README.md`, which `areas/access/datei/core/tests/bundled_fonts_digests.rs`
  checks.
- **CDN** — an entry of `areas/access/datei/core/resources/available_fonts.json`,
  linked from its stylesheet URL (mostly Google Fonts).

`render_font_head` (`areas/access/datei/web/src/viewer/fonts_head.rs`) emits one
`<link>` per adopted family: a CDN family's URL, or a bundled family's
stylesheet on the serving host, `{prefix}/fonts/{slug}.{hash}.css`, which
declares one `@font-face` per face at `{prefix}/fonts/{face}.{hash}.woff2`. `{hash}` is the first 8 hex
characters of the SHA-256 of the file served at that URL, so both are served
with `Cache-Control: public, max-age=31536000, immutable`
(`bundled_fonts::CACHE_CONTROL`); any other name under `fonts/` is a 404. The
presenter's prefix is `{base}/_static` (`Base::statics`), with the route
`{base}/_static/fonts/{file}`, answered through `bundled_fonts::asset`
(`areas/access/datei/server/src/serve/statics.rs`).

The presenter splices these font `<link>`s into the `<head>` from the read
model (`IrDb::get_adopted_fonts_in_conn` → `render_font_head`, in
`areas/access/datei/server/src/serve.rs`), placed after the inline `<style>`
that declares the cascade layers and imports the per-view edition CSS, and
before the chrome stylesheet.
