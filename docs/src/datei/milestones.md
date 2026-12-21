# Milestone handling

How the viewer treats TEI milestone elements — self-closing elements
that carry attributes but no text or children (`<pb/>`, `<lb/>`,
`<handShift/>`, `<milestone/>`, …).

**TL;DR.** A milestone element itself always emits as an ordinary empty
`<tei-{name}>…</tei-{name}>` pair with only its own source attributes
preserved as `data-*` — never `data-ms-*`. What is milestone-specific
happens *around* it: (1) chunk **routing** — an `is_milestone` flag
on the P5 element definition permits splitting on the element with a
bare or single-segment split path, and the split rule places the milestone at the **start**
of the chunk it opens; (2) render-time **attribute propagation** — a
per-kind config surfaces a milestone's attributes as `data-ms-{kind}-{attr}`
on the content that *follows* the milestone (never on any milestone
itself), with optional **carry-in** across chunk boundaries; (3) optional
**value-variant injection** — a per-node config that renders selected
attribute values as a `<datei-label>` child inside the milestone.
Milestones never wrap surrounding siblings.

**Both (1) and (2) follow document order in the bound files.** Routing
applies to a split view; propagation and carry-in apply to every
`file_based` view — split, container or with no chunking — seeded from
the last occurrence before where the rendered text starts, in its file.
A `file_driven` view paints declared windows instead, so milestone
handling does not apply to it. See [`display-units.md`](display-units.md).

Images an image map binds to milestones are not this mechanism: each
anchor governs a range of its own, independent of chunking and of
propagation. See [Governed ranges](images.md#governed-ranges).

## Invariant: milestones never carry `data-ms-*`

One rule, invariant across every code path (render, configuration, the
attribute lists the store provides):

> A milestone element carries only its own source XML attributes as
> `data-{attr}`. It never carries `data-ms-*`, from its own kind or
> from any other kind, regardless of any propagation or carry-in
> configuration setting.

The rationale is semantic: milestones are indicators / context carriers,
not text phenomena. The phenomenon a milestone marks (a page turn, a
hand shift, a column break) belongs to the *content* it governs, not
to a sibling indicator. So the `data-ms-*` axis is always downstream:
the milestone updates the active set; the following non-milestone
content receives the stamps.

Enforcement points:

- Render — the stamping walk in
  `areas/access/datei/store/src/viewer/milestone_stamp.rs`
  gates on `crate::tei::get_element_def(name).is_milestone` and stamps
  only when it is `false`.
- The attribute list of an element in a view —
  `areas/access/datei/store/src/ir/query.rs::list_attributes_for_element_in_view`
  returns only the element's own observed attributes when the target
  is a milestone (same `is_milestone` gate), never `ms-*` options.
- Carry-in element re-emission —
  `areas/access/datei/store/src/viewer/milestone_stamp.rs::carry_in_element_events`
  emits the carried-in milestone with its own raw attributes as
  `data-{attr}` (it *is* a milestone; the shape stays the same as any
  other occurrence of that kind).

Tested by `areas/access/datei/server/tests/renderer/milestone_propagation.rs::milestone_elements_receive_no_propagation`
and `areas/access/datei/store-build/tests/milestone_elements_tab_surfacing.rs::ms_options_not_offered_on_milestone_elements`.

## 1. What counts as a milestone

There are two related concepts. Do not confuse them.

### 1a. The P5 registry flag

`TeiElementDef.is_milestone` in
`areas/access/datei/core/src/tei/elements.rs` is set on
every TEI P5 element that is defined as an empty milestone in the
Guidelines. The doc-comment on the field is authoritative:

> Whether this is a milestone element (pb, lb, cb, milestone, fw)

Grepping `is_milestone: true` yields **30 entries**, notably:

`pb`, `lb`, `cb`, `gb`, `milestone`, `fw`, `pause`, `shift`,
`handShift`, `anchor`, `ptr`, `gap`, `space`, `caesura`, `index`,
`media`, `graphic`, `catRef`, `move`, `witStart`, `witEnd`,
`lacunaStart`, `lacunaEnd`, `damageSpan`, `substJoin`, `addSpan`,
`delSpan`, `link`, `join`, `alt`.

This flag is read by:

- `areas/access/datei/store/src/ir/query.rs::list_milestone_elements_in_view`
  — filters a view's element names to milestones, which lists a view's
  milestone kinds.
- `areas/access/datei/store/src/ir/query.rs::list_milestone_elements_in_file`
  — the milestone element names of one file, as it spells them; read by
  the milestone stamping of a rendered file and by the milestone lookup of
  table and file-driven cells.
- `areas/access/datei/store/src/viewer/milestone_stamp.rs`
  `FilePlans::stamp` — stamps `data-ms-*` onto non-milestone elements only.
- Split routing (`areas/access/datei/store/src/ir/route.rs`) — a bare
  `split_element` or a single-segment `split_path` is a milestone-style
  split at every match; a multi-segment `split_path` is a structural
  split. Which elements may split on a bare path is under §7
  below; a split element must not nest within itself (see
  [Display units](display-units.md#split)).

## 2. HTML DOM emission — milestones are ordinary empty elements

The renderer emits every TEI element identically. The milestone's own
`<tei-{name}>` open/close pair is produced by the same event stream as
any other element; a milestone-specific pass then runs *around* those
events to stamp propagated attributes on the surrounding non-milestone
content (see §6).

### Event pipeline

1. `render_unit_range` (`areas/access/datei/store/src/viewer/render.rs`) loads the unit's
   nodes in document order from SQLite. **XML is never re-read at render
   time** (enforced by `areas/access/datei/store/tests/ir_no_xml_at_render.rs`).
2. `emit_events` in the same file seeds its stack with the reopened chain,
   then walks the node list, which holds only the nodes present in the range
   (`ir::presence`, `areas/access/datei/store/src/ir/presence.rs`). A `keep_only_*`
   slot passes the set of elements it keeps: an element outside it is skipped with
   its subtree, after its leading `Space`, and its attributes are not read. For every present
   `NodeKind::Element` it emits `RenderEvent::Open { name, namespace,
   xml_id, durable_id, attrs }` followed later by a matching
   `RenderEvent::Close`.
   Text nodes emit `RenderEvent::Text`. Nothing on this path
   inspects `is_milestone` — the emission of the milestone element
   itself is uniform.
3. Because load stores `<handShift/>` as a single element node with
   `subtree_end == doc_order` (no children), the walk emits `Open`
   immediately followed by `Close` — the stack push is popped by the
   next `while top.subtree_end < n.doc_order` iteration.
4. `stamp_and_carry_in` (`areas/access/datei/store/src/viewer/milestone_stamp.rs`) mutates
   the event vec in place — appending `data-ms-*` pairs to the `attrs`
   of every non-milestone `Open` following a propagating milestone,
   and (when carry-in is enabled) prepending a synthetic milestone
   `Open`/`Close` pair at the chunk body. See §6.
5. `render_events_to_html_dedup` (`areas/access/datei/core/src/processing/dom_generator_ir.rs`)
   serialises each event verbatim (including any `data-ms-*` pairs the
   stamp pass added).

### Concrete output for `<handShift new="#h2"/>`

```html
<tei-handshift data-new="#h2"></tei-handshift>
```

- Prefix `tei-` comes from `tag_prefix()` for the TEI default
  namespace.
  Foreign-namespace elements would use `tei-x-`.
- Tag name is lowercased on both `Open` and `Close`.
- Each attribute is emitted as `data-{name}` — `attr_name_to_data`
  lowercases and replaces `:` with `-` (so `xml:lang` →
  `data-xml-lang`). Values are HTML-attribute-escaped.
- `xml:id` is projected from the dedicated `nodes.xml_id` column as
  `data-xml-id="…"`.
- Marker classes from `node_marker_classes` become a `class="…"`
  attribute; the reserved prefixes `datei-behaviour-*` and `datei-level-*`
  are projected to `data-behaviour` / `data-pb-level` instead (see
  "Marker classes" in [`architecture.md`](architecture.md)).

### It is NOT an HTML void element

Milestones are always emitted as a paired `<tei-x></tei-x>`, never as
a self-closing HTML tag. This matters for anyone consuming the
rendered DOM: the closing tag is always present. See the empty-element
test in `areas/access/datei/core/src/processing/dom_generator_ir.rs`
which produces `<tei-p data-xml-lang="de"></tei-p>` for an empty
`<p>`.

### The milestone does NOT wrap surrounding content

A milestone that sits inline among text runs remains a **sibling** of
the surrounding text and other elements. The renderer never uses a
milestone as an implicit range boundary that captures neighbours into
a wrapper. Sibling order in the source XML is preserved in the DOM
one-to-one.

## 3. Chunking / splitting on milestones

Owned by `ir::route` (`areas/access/datei/store/src/ir/route.rs`, and its
writer in `areas/access/datei/store-build/src/ir/route.rs`). Splitting is the
`split` chunking's rule, per file. A `container` view's chunks are
matched nodes, which a milestone cannot be the container of — it has no
content — so there a milestone only propagates; a view with no chunking
is not split at all.

`split_rule_from_granularity` resolves a `GranularityConfig` into a
`SplitRule`:

- `PerElement` with a **multi-segment `split_path`** → `SplitRule::PerElementStructural { path }`
- `PerElement` with a **bare element / single-segment path** → `SplitRule::PerElementMilestone { element_name, attributes }`

Both boundary-based rules tile the file through the same helper
(`tile_from_boundaries`). Each rule collects its boundaries in document
order — milestones by name (`milestones_in_file`) or structural nodes
matching the containment path (`structural_boundaries_by_path`, which
selects nodes matching the path's last segment whose ancestor chain
matches the preceding segments), both optionally filtered by attribute
predicates that reuse the Page-Setup slot-picker machinery — as a list
of `(id, doc_order)` at each element's **opening** position. Given
boundaries `b₀ … bₙ`:

- **Middle chunks.** For each `bᵢ`, the chunk root is `bᵢ`, ending at
  `bᵢ₊₁.doc_order - 1`. Content between one boundary element's close and
  the next's open therefore stays with the earlier chunk.
- **Final chunk.** Last boundary → file root's `subtree_end`, so
  trailing siblings of the boundaries' container (e.g. `<back>` after
  `</body>`) ride in the last chunk.
- **Pre-boundary content.** Content before `b₀` merges into the first
  chunk by default (the first chunk is rooted at the file root and runs
  to just before `b₁`). Setting
  `granularity.preamble_as_separate_chunk` (a view configuration key)
  instead gives it a chunk of its own (`[file_root .. b₀ - 1]`). Either
  way the content is kept, never dropped.

With no boundaries, the whole file is one chunk.

Two consequences:

- **The milestone element leads the chunk it opens** — it is the
  first thing rendered in that chunk, not the last thing rendered in
  the previous chunk. `<pb n="42"/>` is the ROOT of chunk `n+1`.
- **Each chunk is the source tree reconstructed over its range.**
  Because chunk roots are typically deep in the tree,
  `render::render_unit_range` (`areas/access/datei/store/src/viewer/render.rs`) seeds its walk
  with the chain of elements still open at the chunk's start (the
  *reopened chain*, from the slot's picker root down) and then:
  - closes every element — reopened or not — where the source closes it
    (at its `subtree_end`), continuing at the parent's level after it;
  - closes the elements still open at the chunk's end;
  - emits an element only where it is **present**: a *leaf* of its
    subtree (a text run or an empty element, `subtree_end = doc_order`)
    lies in the chunk's range (`ir::presence`, `areas/access/datei/store/src/ir/presence.rs`).

  So the source structure is cut at the milestone and nothing else: in
  `<head><pb n="2"/>Poem B</head><p>…</p>` the chunk opened by the `pb`
  holds `head(pb, "Poem B")` with the `p` as its sibling, and the
  previous chunk holds no part of that `head`. An element that straddles
  a cut (its content on both sides) appears in every chunk it has a leaf
  in, each holding its own part. A chunk with no leaf in its range
  renders empty. This is **DOM equivalence** ([`architecture.md`](architecture.md)):
  the parent chain between the slot's picker root and the chunk root
  (e.g. `<tei-text><tei-body>…` for the default `text` picker) is present
  in every chunk, and every element sits under its source parent.
  Sibling counters (the value-variant `Counter`) count
  the elements emitted in the unit.
- **Placement follows presence.** `?at=` and a table's `unit_link`
  resolve a node to the first chunk (in display order) it is present in
  ([`display-units.md`](display-units.md), "Routing").

The attribute-filter form (`PerElementMilestone.attributes`) lets you
split only at milestones matching an attribute predicate — e.g. only
at `<pb type="page">` while ignoring `<pb type="col">`.

## 4. Displaying attribute values

Two independent mechanisms. They both address "surface the value of
a milestone attribute somewhere visible", but they do it in different
places.

### 4a. Chunk labels (navigation-level)

A `LabelGenerator` is stored on the view (or its display unit) and
evaluated at chunk enumeration time; the produced string is the
human-readable chunk title in the chunk navigation (e.g. "Page 42").

`LabelGenerator` parts are defined in
`areas/access/datei/core/src/config/mod.rs` (`Text`,
`AttributeRef { target, attribute, mode, regex }`, `ElementText`,
`Counter`). An `AttributeRef` on the split element's `@n` yields the
label. A part's target is the in-scope element, an element in the unit by
occurrence, or an enclosing element (`ancestor`, read from the node the
unit opens at — [`chunks-two-layer.md`](chunks-two-layer.md)).

An `ElementText` part (and an `ElementText` sort key) reads the element's
text with whitespace collapsed and trimmed. When the view has whitespace
rules (`whitespace.rules`, [`viewer.md`](viewer.md)), the element's subtree
runs through the same `apply_whitespace_rules` pass as the reading text
first, so a label is spaced exactly as the reading text is.

This is **not** a DOM injection — it labels the chunk; it adds nothing
inside the rendered HTML.

### 4b. Value-variant injection (DOM-level)

Configured per-node as rows on the view spec (`value_variants` in
`areas/access/datei/store/src/ir/view_spec.rs`). Each variant
carries its own `LabelGenerator`.

Injection applies to any matched element, not only milestones — a
`<persName>` variant injects into `<persName>` just as a `<pb>` variant
injects into `<pb>`. The value source is the element's own attributes,
a literal string, or a counter; injecting one element's text into
another has no data source at render time and is not offered as an
injection source (it remains available for chunk-label generation).

Each `LabelGenerator` carries an `inject_at` (`start` | `end`, default
`start`). Emission path —
`render::render_unit_range` (`areas/access/datei/store/src/viewer/render.rs`)
walks nodes with an extra per-chunk counter map. On each `Open`, it
picks the highest-`order_idx` matching variant and emits a
`RenderEvent::LabelInsert { text }` **immediately after** the `Open`
(`inject_at = start`) or **immediately before** the matching `Close`
(`inject_at = end`). The element's own content is left untouched.

The DOM emitter
serialises `LabelInsert` as:

```html
<datei-label class="datei-label">42</datei-label>
```

So `<pb n="42"/>` with a value-variant that references `@n` renders
as:

```html
<tei-pb data-n="42"><datei-label class="datei-label">42</datei-label></tei-pb>
```

The injected text is a **child** of the milestone element. The
milestone is not wrapping surrounding content — it is gaining a
child. CSS can key against `tei-pb`, `tei-pb[data-n]`, or
`tei-pb > datei-label`.

## 5. Worked example

Source:

```xml
<p>Hello <handShift new="#h2"/> world <pb n="42"/> end</p>
```

### Without value variants, no split

```html
<tei-p>Hello <tei-handshift data-new="#h2"></tei-handshift> world <tei-pb data-n="42"></tei-pb> end</tei-p>
```

Both milestones sit inline as empty custom elements next to the
surrounding text. Sibling order is preserved.

### With a milestone split on `<pb>`

The paragraph is torn between two chunks. `<pb n="42"/>` becomes the
**root** of chunk N+1. Both chunks hold the elements open at the cut so
the DOM stays intact ("DOM equivalence" in [`architecture.md`](architecture.md)):

Chunk N (ends before the `<pb>`):

```html
<tei-tei><tei-text><tei-body>…<tei-p>Hello <tei-handshift data-new="#h2"></tei-handshift> world </tei-p>…</tei-body></tei-text></tei-tei>
```

Chunk N+1 (starts at the `<pb>`):

```html
<tei-tei><tei-text><tei-body>…<tei-p><tei-pb data-n="42"></tei-pb> end</tei-p>…</tei-body></tei-text></tei-tei>
```

### With value variants matching both milestones

`<pb>` matches a variant of `Text("Page ") + AttributeRef(@n) + Counter`;
`<handShift>` matches a variant of `AttributeRef(@new)`:

```html
<tei-p>Hello <tei-handshift data-new="#h2"><datei-label class="datei-label">#h2</datei-label></tei-handshift> world <tei-pb data-n="42"><datei-label class="datei-label">Page 421</datei-label></tei-pb> end</tei-p>
```

(`421` = `n="42"` + counter value `1` because `<pb>` is the first
`pb` in the chunk.)

## 6. Attribute propagation (`data-ms-*`) and carry-in

Configurable per milestone kind in the configuration.
Stored in the view-config `milestone_prop.{kind}.{mode|attrs|carry_in}`
key family
(`areas/access/datei/store/src/ir/view_config.rs`). Applied at
render time by the stamping pass in
`areas/access/datei/store/src/viewer/milestone_stamp.rs`.

### Kinds

A propagation *kind* is:

- The lowercase element name for a bare milestone element (`pb`, `cb`,
  `handshift`, …).
- `milestone-{unit}` for the generic `<milestone>` element, one kind
  per `@unit` value (`milestone-chapter`, `milestone-verse`, …).
  Missing `@unit` folds to the bare kind `milestone`. The `{unit}`
  segment is normalised to `[a-z0-9-]` via
  `tei::normalise_milestone_unit_token` (`areas/access/datei/core/src/tei/milestone_presets.rs`)
  so any source-provided string produces a `validate_element_name`-safe
  token.

### Config surface

Each kind has three fields (all optional, all view-scoped):

- `mode`: `none` (default), `some`, or `all`.
  - `none` — nothing propagates for this kind.
  - `all` — every source attribute of every occurrence propagates.
  - `some` — only the attributes listed in `attrs` propagate.
- `attrs`: `Vec<String>` of raw source attribute names (`n`, `facs`,
  `xml:id`, …). Ignored unless `mode == some`.
- `carry_in`: `bool`. When true, the last upstream occurrence of this
  kind (before the chunk boundary) is *also* re-emitted as an
  element at the top of the chunk body — additive to any in-chunk
  occurrences (see the `Open`/`Close` synthesis under §6 above).

Default: **every kind opts in explicitly**. The configuration chooses which
kinds propagate; there are no baked-in "always on"
kinds.

### What gets stamped, where

For every propagating kind `k`, the pass walks
the unit's event stream, chain opens first, and, for every
non-milestone `Open`, appends one pair per active attribute:

```text
attrs.push((format!("ms-{k}-{lower_attr}"), value));
```

`lower_attr` follows the emitter's own normalisation
(`attr_name_to_data` in `dom_generator_ir.rs`): lowercase, `:` → `-`.
So `xml:id` becomes `xml-id`; `handShift` becomes `handshift`.
Values are HTML-escaped by the emitter.

The pass **never stamps `data-ms-*` on a milestone `Open`** — the
invariant at the top of this doc. A milestone occurrence still
updates the kind's active set, which takes effect on the *next*
non-milestone element.

### Carry-in (across chunks)

When a chunk starts mid-document, the pass looks up the last
occurrence of each propagating kind in the chunk's file whose
`doc_order < chunk_start` and seeds the "active set" from it. A
container chunk starts at its matched node, so a `<pb>` between two
chapters carries into the next. In a view with no chunking, the start
is the rendered node itself. Every reopened ancestor `Open`
(the ancestor chain) and every body event before the first in-chunk
occurrence therefore carries the upstream kind's `data-ms-*`.

### In table and band cells

A `node` value part — in a DaTEI table cell or a driven band cell —
paints its matched element's subtree through the same pass, seeded
strictly before the matched node, in its file: a verse carries the page
it starts on, and a `<pb>` inside the verse replaces it for what
follows. Each file's plan is kept for the whole cell render and every
painted node seeds by binary search on `doc_order`
(`milestone_stamp::NodeStamper`), reading only what the render asks
about (below). The same split-axis suppression applies.

With `carry_in == true`, a table narrowed to the current chunk also
matches each carried-in occurrence — the last one of the kind strictly
before the chunk, which a text slot re-emits at the chunk's top. It is
a candidate like any node of the chunk, placed before all of them, so a
`pb` row fires first for the page the chunk opens on, and the row's
filter and condition still decide. A table that ignores chunk
boundaries sees that occurrence anyway, so nothing is carried into it.

A cell can also *print* where its node sits: the `milestone` value part
emits one attribute of the last occurrence of one kind strictly before
the matched node (`{"type":"milestone","kind":"pb","attribute":"n"}` —
the page a verse starts on), and `milestone("pb", "n")` reads the same
in a row or cell condition. Nothing, or `""`, when no occurrence
precedes the node. This reads every source attribute, whatever the configuration
propagates, and a page turn inside the node does not change it —
that is the stamping's business. Both arguments of `milestone(…)` are
quoted literals, so the kinds a table looks up are known before it
renders (`milestone_stamp::MilestoneLookup`), which reads through the
same covered range as the stamping (see "What a render reads").

### What a render reads

A render reads the occurrences around the positions it renders. Per
file it holds a **covered range** of `doc_order`, half-open
`[lo, hi)`, and per kind:

- the **seed**, the last occurrence strictly before `lo`;
- the **rows**, every occurrence inside `[lo, hi)`, in document order.

Each request names a start and an end. A chunk text slot requests its
rendered span. A painted node requests its span, from its `doc_order`
to its `subtree_end` (to the unit's end when the paint is clipped). A
carry-in requests its start alone. A `milestone` lookup at a position
`x` requests `[x, x)`: the seed before `x` and the rows below it.
A table covers the span of each scope range, and a driven window the
spans of its cell nodes, before the first is painted. A cover is
recorded per file as the hull of its spans and read at the file's first
use, so a file nothing is rendered from costs nothing.
A request below `lo` reads the occurrences down
to its start and re-reads the seed before it, which replaces the old seed. A
request past `hi` reads the occurrences up to its end. A request
inside the range reads nothing. Each read's bounds are disjoint from
the rows already held, so its rows are placed in front of or after them
as read. The occurrence-by-node map that stamping uses holds exactly
the rows. The lookup keeps its own range per file, holding the source
attributes of each looked-up kind's occurrences.

Each read is a seek on `idx_nodes_source_element_doc_order`. The
exception is the generic `<milestone>` seed, which takes the last
occurrence of each `@unit` and reads every earlier `<milestone>` of the
file.

There is one range per file, so it grows to the **hull** of the
render's requests. Two requests far apart in one file read everything
between them. A whole-file table, a carried ancestor far above the
unit, or a painted container that spans a chapter therefore costs
about what reading the whole file costs, never more than one seed read
per downward growth on top of that.

Kinds are resolved once per file, from the file's milestone element
names, the split axis and the view's `milestone_prop.*` configuration.
A kind with nothing in the current range stays in the plan, since it
may have occurrences outside it. `<milestone>` unit kinds are added as
reads return their units. Carry-in elements are emitted in the order
of the file's element names, byte order, with the `<milestone>` unit
kinds sorted at its place.

### Carry-in element (re-emission at chunk top)

Separate from the `data-ms-*` seeding, when `carry_in == true` the
pass synthesises a fresh milestone `Open`/`Close` pair from the same
upstream occurrence and splices it after the reopened ancestor chain
— so the chunk visibly shows *which* page (or column, or hand) is
active at its top. The synthesised element carries only its own
source attributes as `data-{attr}` (never `data-ms-*` — it is itself
a milestone).

### Split-axis suppression

If the file is split at kind `k`, propagation for `k` is redundant
(every chunk is already scoped to a single `k`-value). The pass
detects this via `resolve_granularity` and skips `k` entirely for
that file. Other kinds propagate normally.

### Determinism

The render is byte-deterministic. Propagation preserves this by using
`BTreeMap` for the active-set (kinds are stamped in sorted order)
and by grouping `<milestone>` per-unit kinds through a `BTreeMap`
before resolving carry-in.

## 7. Edge cases and gotchas

- **Never HTML-void.** A milestone always renders as a paired
  `<tei-x></tei-x>`. Do not assume self-closing when consuming the
  DOM.
- **Milestone attrs → `data-*`, standard rules.** `@rend` →
  `data-rend`, `xml:lang` → `data-xml-lang`, and `xml:id` is
  projected from the dedicated `nodes.xml_id` column as
  `data-xml-id`.
- **Only `is_milestone: true` names may split on a bare or
  single-segment path.** DaTEI does not check this: a bare or
  single-segment split on a non-milestone element is routed as a
  milestone-style split (`PerElementMilestone`). So splitting at `<div>` requires a multi-segment
  `split_path`; splitting at `<pb>` or `<handShift>` does not.
- **Attribute-filtered milestone splits.** `PerElementMilestone`
  carries an optional `attributes` predicate list (reused from
  Page-Setup slot picking) — split only at milestones matching the
  predicate.
- **`preamble_as_separate_chunk`.** Content before the first boundary
  merges into the first chunk by default;
  `granularity.preamble_as_separate_chunk` gives it a chunk of its own
  instead. Never dropped either way.
- **Value-variant injection is additive.** The `<datei-label>` child
  is inserted **after** the `Open` event, so the milestone still
  carries its original `data-*` attributes. Two independent selectors
  work: `tei-pb[data-n="42"]` (attribute-based) or
  `tei-pb > datei-label` (child-based).
- **Marker classes are orthogonal to milestone status.** If a
  milestone's ODD element-spec references attributes for
  cascade-preservation, `datei-no-*` classes are stamped on the
  milestone node exactly the same way as on any other element (see
  "Marker classes" in [`architecture.md`](architecture.md)).
- **CSS handles.** Milestones are styled purely via CSS — no
  behaviour-driven HTML rewrite ("The render contract" in
  [`viewer.md`](viewer.md)). Useful selectors:
  `tei-pb`, `tei-pb[data-n]`, `tei-pb[data-n="42"]`,
  `tei-handshift[data-new]`, `tei-pb > datei-label`.
- **Foreign namespaces.** A milestone element in a non-TEI namespace
  would render as `<tei-x-{name} data-ns="…">…</tei-x-{name}>` — no
  TEI P5 milestone is in a foreign namespace by construction.
- **Propagation never touches milestone elements.** The `data-ms-*`
  axis appears only on non-milestone content following a milestone;
  the milestone itself carries only its own source attributes. See
  the invariant at the top of this doc.
- **Split-kind propagation is suppressed.** A file split at `<pb>` will
  never carry `data-ms-pb-*` on any element in that file — each chunk
  is already scoped to a single `<pb>` value, so the axis is
  redundant. Configure it as usual; the render pass detects the
  redundancy.
- **`data-ms-milestone-{unit}-{attr}`.** The generic `<milestone>`
  element propagates per `@unit`. Two occurrences with different
  `@unit`s carry independent axes on the same following content.
  Empty/missing `@unit` folds to the bare kind `milestone`.

## Summary

Milestones are handled by:

1. **A P5 flag** (`is_milestone`) that gates a chunk-routing shortcut
   (split on a bare or single-segment path).
2. **A routing rule** (`SplitRule::PerElementMilestone`) that places
   the milestone at the START of the chunk it opens; the chunk is the
   source tree reconstructed over its range.
3. **The renderer's uniform empty-element emission** —
   `<tei-{name} data-…></tei-{name}>`, no wrapping, no self-closing.
4. **A render-time propagation pass**
   (`viewer::milestone_stamp`, `areas/access/datei/store/src/viewer/milestone_stamp.rs`)
   that stamps `data-ms-{kind}-{attr}` on the content *following* each
   propagating milestone kind (never on milestone elements themselves),
   with optional carry-in across chunk boundaries and optional
   re-emission of the carried-in milestone at chunk top. Configured
   per kind (`milestone_prop.*`); opt-in per kind, defaults to none.
5. **An optional value-variant** that injects a `<datei-label>`
   child carrying an attribute-derived label.

The one invariant across all five: a milestone element's own emission
is always its own source attributes as `data-{attr}`, and only those —
never `data-ms-*`.
