# Search strings and the search index

The engine turns one view's read model into **search strings**: the token
sequences a reader could search for. It reads the read model and writes
nothing. Code: `areas/access/datei/core/src/ir/search_strings/` (the pure
part) and `areas/access/datei/store/src/ir/search_strings/` (the walk). The
**index** stores the strings of a project's searched views in the
`search_*` tables. Code: `areas/access/datei/store-build/src/ir/search_index/`,
the only writer of those tables; its reads are in
`areas/access/datei/store/src/ir/search_index/`.

## Inputs

- **A view.** Its bound TEI files (in `sort_index` order), its units
  (`view_config::resolve_unit_model`) and its search segment elements
  (`view_config::resolve_search_segment_elements`; default `p`, `l`, `ab`,
  `head`, `item`, `cell`).
- **A search profile.** The project's profile (`search_profile` in the
  configuration document), or the shipped default,
  `areas/access/datei/core/resources/search-profile-default.toml`. Every element-specific behaviour
  comes from it; the engine names no element of it
  (`areas/access/datei/core/tests/search_strings_no_element_names.rs`). The only element names in
  the engine are the TEI scope structure `text`, `front`, `body`, `back`.
- **For a `file_driven` view, its windows**: the cells (`driven_cell`)
  its loaded driving file resolved to a node.

## Tokenization

Each character has one class, by this order: the profile's
`standalone_chars` (a one-character token of its own), its
`extra_word_chars` (word), whitespace (separator), then the Unicode general
category — letters, numbers, marks and private-use characters are word
characters, format and control characters are stripped (the token continues
across them), anything else separates. A profile `join_hyphens` character
ending the text right before an empty `join` element is dropped. The tag
capitals U+E0041–U+E005A are reserved: the case index writes them for the
ASCII capitals, and the profile refuses them in `standalone_chars` and
`extra_word_chars`, so no token holds one of its own.

A token keeps its **spans**: one per text-node fragment, as a range of Unicode
scalar values of the node's stored `text_value`, with the node's `doc_order`
and its interned ancestor set.

## The forms

- **Diplomatic:** NFC and per-character lowercase. `ſ`, ligatures and `ς`
  stay as the source has them.
- **Normalized:** full case folding, NFD, combining marks removed, NFC, then
  the profile's spelling substitutions in order. Each `from`/`to` is folded
  the same way first; a `from` that folds to nothing (only combining marks)
  is ignored. A substitution whose `from` or `to` contains whitespace is a
  profile error.
- **Normalized, case kept:** NFD, combining marks removed, NFC, then the
  substitutions with `from` and `to` as given, and no case folding. Case-
  sensitive normalized search compares it. The index stores it as `norm_case`;
  the reader-query parser derives it for a query token.

A token whose normalized form is empty — one of only combining marks, or
one a substitution deletes entirely — takes its diplomatic form as its
normalized form. Every token therefore has one non-empty term without
whitespace in each of its stored forms (case form, diplomatic, normalized).

## Rules

A rule is an element, an optional attribute predicate (presence, or equals),
an optional ancestor predicate and a kind. Among the rules whose predicates
hold for an element, the highest specificity wins (element + attribute +
ancestor > element + attribute > element + ancestor > element), ties to the
first. Two rules of equal specificity that can match the same element must
prescribe identical behaviour (`kind`, `trim`, `inner_whitespace`,
`qualifier`, `children`), unless their attribute predicates are mutually
exclusive; otherwise storing the profile (`SearchProfile::validate`, when the
configuration is applied) refuses it and names both rules. An element with no rule, and a rule with no `kind`, is `join`.

| Kind | Effect |
|---|---|
| `join` | Its content continues the surrounding token. |
| `split` | A token boundary before and after it. |
| `omit` | Its content is dropped. |

The rule's `children` list child elements the element leaves out
(`{ element = "am", role = "omit" }`); `omit` is the only role. Variant
points and attribute values come from the realisation declaration (below),
not from rules.

Further rule properties: `trim` (`before`, `after`, `both`) removes the
whitespace boundary next to the element, as the default profile does at an `lb`,
`pb` or `cb` that has `break="no"` (TEI att.breaking) or lies inside a `w` —
`before` the trailing whitespace
of the text right before it, `after` the leading whitespace of the node
right after it. `after` reaches only that next node: if it is an element,
or the segment ends first, nothing is removed; `inner_whitespace = formatting`
treats the whitespace directly inside the element as formatting (its
whitespace-only text children are dropped and the gaps between its children
add no boundary), not the whitespace inside its descendants, which follow
their own rules; `qualifier` names an
attribute whose value joins the element's ancestor-set entry as
`element@attr=value`.

A profile with a key or rule kind this format dropped (`normalized_from`,
the kinds `variants` and `optional`, the child role `reading`) is refused
naming it; the configuration converter lifts them into realisations when it
brings a document of an older format current.

## The realisation declaration

The variant points and the attribute values the search reads come from the
project's `[[project.realisation]]` list, or from a built-in TEI declaration
when the project stores none. A **place** is one of three:

- a **value** place `element/@attribute`: the attribute's value is the
  element's normalized form;
- a **pair** place `element/form|form`: the element's children of those names
  are its forms;
- an **optional** place `element`: its content is present or absent.

Diplomatic search finds the levels of a realisation that its
`search.diplomatic` names, or, by default: for a pair place every form but the
editorial ones (`corr`, `reg`, `expan`, `ex`, `supplied`, `me:norm`); for an
optional place the level `none` and the element's level unless the element is
editorial; for a value place `text`, unless the attribute is `orig`, and the
attribute's level only when the attribute is `orig`. A form diplomatic search
finds enters the source sequence, and the normalized sequence too unless the
place has a form it does not find, which stands for it there; a form it does
not find enters the normalized sequence only. Forms of one place that enter
the same sequence are the readings of a variant point; forms that enter
different sequences (`sic` and `corr`) are one search string. A project that
declares no realisation is read under the built-in TEI declaration; one that
declares any uses its own alone ([`realisation.md`](realisation.md), "Search").
Text directly inside a pair place's element, and children that are no form,
are not read. Where a declaration and a profile rule both apply to an element,
the declaration decides how its forms are read, and the rule its whitespace
(`trim`, `inner_whitespace`, `qualifier`) and `omit`.

## Two token sequences

A search string keeps two token sequences. The **source** sequence holds the
tokens of the text as the file has it: the case form, the diplomatic form and
the spans. The **normalized** sequence holds the tokens of the text as the
edition normalizes it: the normalized form, the normalized form with its case
kept, and the spans. The two are one sequence unless a place of the
declaration routes a form to one sequence only.

An element with a value place whose attribute it carries gives one sequence
the attribute's value in place of its content: the normalized sequence where
diplomatic search finds the `text` level, the source sequence where it finds
the attribute's level but not `text`. The other sequence keeps the content
(where diplomatic search finds neither, the source sequence holds nothing of
the element):

- The value is tokenized at the element's start, in the sequence that holds it.
  Its spans are the element's text nodes up to the first segment close: the
  tokens of the value are placed and marked on the source text they replace.
- An empty value gives no token.
- A nested element with a value place inside such an element gives
  nothing of its own; the outer value stands for the whole content.
- An element with no text node in the value's segment gives no token.

The place applies only where the text around it enters both sequences: not
inside a form that one sequence reads, nor inside another element's value. It
applies inside every reading: a segment's readings each carry both sequences.

## Whitespace boundaries

The read model records the whitespace gap before a node (`ws_before`) and before
an element's end tag (`ws_trailing`). A gap holding a space or a word
boundary (between children of element-only content) is a token boundary,
except directly inside `formatting` content and next to a `trim` — see
[`whitespace.md`](whitespace.md).

## Segments and units

A **segment** is the text of one segment element, including its variant
points. A segment ends at the start and end of every segment element, at
every node outside the index and at the end of a file. Inside a variant
point a segment element is transparent: it neither ends the segment nor
anchors one. Text outside every segment element is loose text: segments
without an anchor.

The **anchor** of a segment is its innermost enclosing segment element
outside every variant point. The anchor of any node is the one in effect
where the walk reaches it.

A **unit** is the view's: `Whole` is unit 0; `Chunks` are the `route_map`
chunk indexes; `DrivenWindows` are window sets (below). In a `Chunks` view
a node belongs to the containing chunk with the greatest start at its
**placement**: its own position, or, in a split view, an element's first
leaf (its first text run or empty element, as in `ir::presence`), so an
element whose start tag precedes a cut and whose content follows it belongs
to the later unit. A node in no chunk is not indexed. A segment belongs to
the unit of its first item; a variant point to the unit of its placement. Its
**last unit** is the unit of its last character: its own unit, unless its
last token crosses a unit boundary.

A `file_driven` view's unit is a **window set**: a node lies in every
window with a cell whose node's subtree holds it (`doc_order` from the
cell node's to its `subtree_end`), so in any number of windows — a cell
nested in another window's cell, a node two windows point at, a `<ptr>`
several windows share — or in none. A node in no window is not indexed.
Membership is structural, as a node's chunk is: what the window then paints
does not change it. The walk computes it per file in one sweep over the
cells resolved into the file, and interns each set of windows, by their
`window_id`s, in a `WindowSets` shared across the view's files; the unit is
the set's id. A string is one row whatever its windows.

An element in scope that lies in no unit, with units inside it — a `<p>`
whose `<seg>`s are cells, a `<div>` holding chunks — keeps its rule for
them: an omitted element is skipped, a segment element anchors the
segments inside it, and its `inner_whitespace` and qualifier apply; the units
inside an optional element that diplomatic search does not find, a `<supplied>`
around lines, are read by the normalized sequence only. A variant point belongs
to the unit of its placement, so a pair place's element, or an optional element
that is a variant point, is not indexed where it lies in no unit.

A **unit boundary** is a node whose unit differs from the open segment's.
It ends the segment at the next token boundary, so a token across it stays
in the unit where it starts:

- when the flow already sits at a token boundary — after a break, or after
  a separator or standalone character — the segment ends at once;
- otherwise it ends at the next break, segment boundary, separator or
  standalone character of a text, or variant point.

The boundary stays pending until then, even if the flow returns to the
segment's unit first.

## Scope

A node is indexed when its innermost ancestor-or-self `front`, `body` or
`back` whose parent is a `text` element is `front` or `body`.

## Readings

A segment with variant points has several **readings**: a choice of one
reading per reachable point. A point is a set of forms that enter the same
sequence (an `app`'s `lem` and `rdg`, both found) or an optional element
whose level diplomatic search finds (`del`), present or absent. Forms that
enter different sequences (`sic` and `corr`) are no readings of each other, and
one string holds both. Nor is the content of an optional element diplomatic
search does not find (`supplied`) a reading: the normalized sequence holds it
in every string, unless it lies in a form that only the source sequence reads,
and the source sequence never does, so a segment supplied whole is a string
only normalized search finds. Each reading is one search string, labelled with
the reading element, its role (`reading`, `present`, `absent`) and its
`@wit`. At most `READINGS_CAP` (16) strings are produced per segment, in this
order: uniform (every point takes reading k), coverage (each reading not yet
taken once, the first reading elsewhere), then the remaining combinations in
lexicographic order. A segment over the cap is `capped`; `combinations` holds
the full count.

In detail, points are numbered in document order (pre-order, nested points
after the point that holds them) and:

1. **uniform:** for k = 1, 2, … up to the most readings of any point, every
   point takes reading k; a point with fewer readings keeps its last;
2. **coverage:** for each reading not yet taken, in document order, one
   string taking it and the readings leading to it, the first reading
   everywhere else;
3. **lexicographic:** the remaining combinations, the first point most
   significant; a reading's inner combinations iterate before the next
   reading.

A string already emitted is skipped. A segment without points has one
string.

## Ancestor sets

`AncestorSets` interns, across the files and views it is passed to, the
atoms (element names and qualifier atoms) and the sorted sets of them that
stand above a text node. A span carries the id of its set.

## Streaming API

```rust
for_each_search_string(conn, view, &profile, &mut sets, &mut window_sets, |s| { … })
for_each_search_string_in_file(conn, view, file, &profile, &mut sets, &mut window_sets, |s| { … })
```

Both call the closure with each `SearchString` (segment sequence, unit,
last unit, anchor, document range, reading index and labels, tokens,
`combinations`, `capped`), holding one file in memory at a time. The
`_in_file` form walks one bound file; units stay the view's and
`segment_seq` counts from 0 within the file. A `file_driven` view's window
sets are interned into `window_sets`, one per view, which also counts the
text in no window (see "Build", `outside_windows`).

## Preview

`NodeFilter` narrows the strings of one bound file to those anchored at a
node's anchor; for a node in loose text, to the strings with a span inside
its subtree. A capped segment is marked with `(16 of N combinations)`. For a
`file_driven` view the strings are followed by one line per window set of
the file, `unit <id>: windows <window id> …`; the ids are numbered within
the file, not the index's.

## The index

A view is **searched** unless its `search.exclude` is set
(`view_config::resolve_search_excluded`); `search_index::has_searched_view`
names whether a project has one. `build` refuses a project with no searched
view, and the Rebuild skips the build then (its fifth step,
`areas/access/datei/store-build/src/rebuild.rs`). The index is derived state:

| Table | What it holds |
|---|---|
| `search_segments` | One row per search string: view, file, `segment_seq` (per view and file), reading index, unit, anchor node (`NULL` for loose text), the reading labels, the source token forms (`case_forms`, `dipl`, each the tokens joined by single spaces) and the spans as a little-endian blob: per token its spans, each with its text node and that node's `doc_order`; the normalized token forms (`norm`, `norm_case` — the case-kept normalized forms, aligned with `norm`) and `norm_spans`, the spans of the normalized sequence in the same encoding, `NULL` when the two sequences agree (the spans are then `spans`); and the source sequence's own normalized forms, `src_norm` and `src_norm_case` (aligned with `spans`), empty when the two sequences agree, since `norm` and `norm_case` then hold them. |
| `search_fts` | FTS5 over `norm`, `dipl` and `src_norm`, with `search_segments` as external content. Its `ascii` tokenizer counts every ASCII punctuation character as a token character, so whitespace alone splits and each term is one token. |
| `search_case_fts` | FTS5 over each `search_segments` row's `case_forms` (same rowid), contentless, with `search_fts`'s tokenizer. Each ASCII capital A–Z is written as its tag character U+E0041–U+E005A (`search_index::case_term`), which `ascii` does not fold, so its terms keep their case. |
| `search_norm_case_fts` | FTS5 over each `search_segments` row's `norm_case` and `src_norm_case` (same rowid), contentless, with `search_case_fts`'s tokenizer and tag-character writing. |
| `search_rows` | 1:1 with `search_segments`: view, file, `segment_seq`, unit, last unit, the ancestor mask — bit *n* for ancestor atom *n* below 63, bit 63 for any higher atom (stored `u64 as i64`) — and the row's document range: `doc_first` and `doc_last`, the `doc_order` of the first and the last text node of its spans (across a unit boundary too). |
| `search_vocab` | One row per distinct (case form, diplomatic, normalized) token of the source sequence, with its count. |
| `search_norm_vocab` | One row per distinct (`norm_case`, `norm`) token of the normalized sequence and, where the two sequences differ, of the source sequence's normalized forms, with its count. |
| `search_ancestor_atoms`, `search_ancestor_sets` | The interned atoms and sets the spans name. |
| `search_window_sets` | Per `file_driven` view, its window sets: one row per set id and `window_id` of the set. The `unit` and `last_unit` of the view's rows are set ids; `search_index::window_sets` reads them. |
| `search_fst` | An `fst::Set` of the distinct terms of `search_norm_vocab.norm`. |
| `search_diagnostics` | `cap` rows (a segment over the cap) and `outside_windows` rows (a searched `file_driven` view's text in no window). |
| `search_index_meta` | The fingerprint, `ENGINE_VERSION`, build time and counts. |
| `search_index_inputs` | The fingerprint's parts: one row per part name and its digest. |

The tables have no foreign keys, so deleting a view or a node leaves them
as they are; `search_index::clear` empties them — the content tables and
`search_case_fts`, then `search_fts`, both FTS tables by their `delete-all`
command. These leave the index missing: every writer of loaded rows, through
`db::clear_built_indexes`, which empties the index and the field values when
either is built: the file load (`load::load_in_conn_ex`) and
`config_doc::apply_config`. The Rebuild builds the index after both, so a
read model's index is built over its final rows. The fingerprint hashes the loaded
rows it reads (each file's `content_hash`, and node ids through the
`view:<id>` parts), so two databases holding the same rows, node ids
included, give the same fingerprint.

## Build

`search_index::build` replaces the index in one `BEGIN IMMEDIATE`
transaction. A failure at any step rolls the transaction back, so the
previous index stays as it was.

1. **Refusals**, before anything is written: no searched view; a
   searched view with bound TEI files whose units are chunks with none in
   `route_map` ("view '…' has no chunks; rebuild its route map before
   building the search index", in the engine's words), or windows with none in `driven_window`
   ("view '…' has no windows; load its driving file before building the
   search index"); a bound
   TEI file without a `content_hash` (the fingerprint's error, naming the
   file). A searched view without bound TEI files has nothing to index and
   is left out.
2. The **fingerprint**, inside the transaction.
3. The content tables and `search_case_fts` are emptied, and
   `search_case_fts`'s automerge is turned off; `search_fts` is left to its
   `rebuild`.
4. Each searched view, by id, and each of its bound TEI files, in bind
   order, is walked with `for_each_search_string_in_file`, one file in
   memory at a time. Each string becomes a `search_segments` row, its
   `search_rows` row and its `search_case_fts` row, with ids counted from
   1. An error inside a file is `SearchIndexBuild`, naming the view and the
   file. Progress is reported
   when a view starts and every 500 files of it, and after its last. After
   a view's files, its window sets are written to `search_window_sets`.
5. `search_vocab` (each token of the source sequence of every string
   counted), `search_norm_vocab` (each token of the normalized sequence and of the source sequence's normalized forms), the
   ancestor atoms and sets, the FST of the distinct terms of
   `search_norm_vocab.norm` (sorted by UTF-8 bytes) and the diagnostics are written.
6. `search_fts` is rebuilt from `search_segments` with automerge off, then
   optimized, and `search_case_fts` and `search_norm_case_fts` are optimized; automerge is set back to 4
   (SQLite's default) on both and each one's `integrity-check` runs; an
   index failing it is `SearchIndexCorrupt`.
7. The `search_index_meta` row: the fingerprint, `ENGINE_VERSION`, the
   build time, the segment count (strings with reading index 0), the row
   count (strings), the term count (distinct normalized terms) and the
   `cap` count; and a `search_index_inputs` row per fingerprint part.

When another connection holds the project's write lock, `BEGIN IMMEDIATE`
waits for the connection's `busy_timeout` and the build is
`SearchIndexBusy`: "another write to this project is in progress, most
likely a running search-index build".

**Diagnostics** (`search_diagnostics`, and the `BuildReport`):

- `cap` — one per segment over the cap: "16 of N combinations indexed",
  with its view, file and `segment_seq`;
- `outside_windows` — one per searched `file_driven` view with text in no
  window: "N text nodes lie in no window", counting the text nodes in
  scope, in no window and outside every omitted element, that hold a
  character that makes a token (a word or standalone character); the text
  of a variant point that starts in no window counts too.

The Rebuild reports the build's progress as `RebuildProgress::Search`;
activation logs only the step's start, not the progress, the `BuildReport`
or its diagnostics. `search_index::discard` is `clear` in one lifecycle transaction.

## Result sets

A view's `search.result_sets` (`view_config::resolve_search_result_sets`,
model in `areas/access/datei/core/src/ir/search_result_sets.rs`) is
a JSON list of **result sets**: named entities that a hit is listed under.
A set is an entity in the search profile's condition form: an `element`, an
optional `attr` (`name`, optional `equals`) and an optional `ancestor`
element name. Sets overlap by design: a hit inside a verse is listed under
every set whose entity contains it. The key is read at query time, so it is
not part of the fingerprint.

| Field | Meaning |
|---|---|
| `id` | URL key, `[a-z0-9-]+`, unique per view. `units` is reserved for the unit listing. |
| `name` | Display name, not blank, unique per view. |
| `label` | `{"attribute": name}` or `{"child": element}`; absent means the element name and position. |
| `snippets` | `{"mode": "off"}`, `{"mode": "context", "tokens": n}` (1–100, default 8) or `{"mode": "element", "max_chars": m}` (1–2000, default 300); absent means context with 8 tokens. See "Snippets". |
| `line_break` | The separator a snippet shows at a non-joining line break (see "Snippets"); not empty; default a space. |
| `grouping` | The id of a dimension of the project (see "Dimensions"); absent means none. |

Element, attribute, ancestor and label names use the profile's
case-preserving name check (`xml:id` and `xml:lang` are valid attribute
names). Applying the configuration refuses an invalid list, and the
project's build fails.

## Dimensions

A **dimension** is a named set of entities whose labels are values readers
can filter results by and listings can group their entries by. The project's
list is stored under `project_meta.search_dimensions_json`
(`IrDb::get_search_dimensions_in_conn`, `set_search_dimensions_in_conn`;
model in `areas/access/datei/core/src/ir/search_dimensions.rs`) and
carried by the configuration document in list order. An absent row means no
dimensions; a stored list that fails validation is an error. Like result
sets, dimensions are read at query time and are not part of the fingerprint:
changing them, or a grouping, leaves the index status unchanged.

A dimension has the entity condition of a result set (`element`, optional
`attr`, optional `ancestor`; shared type `EntityCondition`, spelled out flat
in the JSON) and:

| Field | Meaning |
|---|---|
| `id` | `[a-z0-9-]+`, unique in the project; `view` is reserved for the built-in View dimension. |
| `name` | Shown to readers; not blank, unique in the project (compared trimmed), and neither "View" nor the project's `view_filter_label` (any case), the names of the built-in View filter. |
| `label` | Required: `{"attribute": name}` or `{"child": element}`, where an entity's value comes from. A dimension without one is refused, naming it: `dimension "<id>": a label is required`. |
| `display_labels` | A list of `{value, label}`: the label shown for a value. A value appears once (compared as `normalise_value` reads it, so values differing only in whitespace collide), a label is not blank. |
| `filter` | Whether readers can filter by the dimension; `false` means it only groups. |

A project has at most 8 filter dimensions (`MAX_FILTER_DIMENSIONS`) besides
the built-in View filter; grouping-only dimensions do not count. A list with
more is refused wherever it is validated (storing it, applying the configuration):
`<n> dimensions are filters; a project may have at most 8`. Together with
the 50 values of a filter dimension, this bounds a search URL (see "Search
URLs").

A **grouping** is a dimension id in a result set's `grouping` or in the
view's `search.unit_listing` (`{"grouping": id}`, read through
`view_config::resolve_search_unit_listing`). A grouping that names no
dimension of the project is refused when the view setting is saved and when
it is read, naming the view and the id. Saving a dimension list that leaves
out (or renames) a dimension a stored grouping still names is refused,
naming the dimension and each view and listing that uses it.

A **scoped filter** is a dimension id in the view's
`search.scoped_filters` (a JSON list, read through
`view_config::resolve_search_scoped_filters`): a filter the view's
view-scoped search offers (see "View-scoped search"). Each names a filter
dimension (`filter: true`) of the project, once; anything else is refused
when the view setting is saved and when it is read, naming the view and the
id. Saving a dimension list that leaves out a dimension a scoped filter
names, or makes it grouping-only, is refused, naming the dimension and each
view that offers it.

Applying the configuration leaves out a dimension that can never match: no
element of its name in the project's nodes, or none with the attribute (and
`equals` value) the condition asks for, or none below an ancestor element of
its `ancestor` name. An `xml:id` is read as the query path reads it: a
collided id (`name__dup2` in the table) is its source value. They also leave
out a grouping that names a dimension the project does not have, and a
scoped filter that names no filter dimension of the project. Each is
reported as a `DroppedArtefact` (`Dimension`, `Grouping`, `ScopedFilter`)
in the Rebuild's report (`RebuildReport::dropped`), which activation does
not log. A document whose groupings or scoped filters are not
well-formed is refused before anything is written. A document without dimensions leaves the project with
none.

### Limits

Two limits hold for a dimension's values in the searched views
(`search_query::searched_views`). Storing a list through
`set_search_dimensions_in_conn` enforces them; applying the configuration
does not (see the table below):

- **A filter dimension (`filter: true`) has at most 50 values.** A grouping-only
  dimension has no limit.
- **No two values of a dimension show the same label.** A value shows its
  display label, else its own text; a display label equal to another value's
  display label, or to the text of a value without one, is refused. Labels
  compare as `normalise_value` reads them, case kept.

`search_query::dimension_problems` computes both from the data
(`load_dimension_values`, no deadline), as `DimensionProblem`s naming the
dimension and the count, or the label and both values;
`project_dimension_problems` does so for the stored list over the searched
views.

| Where | What happens |
|---|---|
| `set_search_dimensions_in_conn` | refuses the list with `IrError::DimensionProblem`, the first problem found |
| applying the configuration (`config_doc::apply_config`) | stores the list unchecked (`set_search_dimensions_unchecked_in_conn`); a problem is no `DroppedArtefact` and does not fail the build |

Beside the problems, `search_query::scoped_filters_without_values` lists,
per searched view with a view-scoped search, each scoped filter whose
dimension has no value in the view's files (`ScopedFilterWithoutValue`).
Readers are offered no such filter, so it is no problem.

## Dimension values

`search_query::load_dimension_values(conn, views, dimensions, deadline)`
reads the values of the project's dimensions in the given views (ids, in
view order) from the nodes and returns `ProjectValues`, or `None` when the
`deadline` (optional) passes first. It runs under an `Interrupt` and a
ticking `Clock` like every query-time loop, and is called at query time
only: the index, its build and its fingerprint never see it.

- **Entities.** Each dimension's entities are read with the result-set
  entity query over the whole of every file of the views, so the
  dimension's `attr` and `ancestor` apply as they do for a result set.
- **Values.** An entity's value is its label: an attribute label is read
  for all of a dimension's entities in one statement (an `xml:id` is its
  source value, without a collision suffix); a child label is the text of
  the entity's first such child, read as a result set reads it: the
  first child of every entity is found in one statement, then each child's
  subtree is read in one statement, with the names of the elements open
  above it read once per parent (and not at all when no profile rule depends
  on an ancestor). A read value is cut to 4000 characters; a value that
  reaches the cap is still used, cut, and is listed in
  `ProjectValues::capped` (dimension id, the first 100 characters), once
  per value. The label is normalised by
  `search_dimensions::normalise_value`: whitespace runs collapsed to one
  space, trimmed, case kept; an empty result is no value and the entity is
  left out. The same function compares a dimension's display-label values
  (shared normaliser, not "trimmed"), so values that differ only in
  whitespace collide when saved. Values are compared as code point strings.
  The dimension's `display_labels` are applied to the normalised value;
  a value without one is shown as itself. A display label whose value no
  entity has is listed in `ProjectValues::unused_labels` (dimension id,
  normalised value), in configured order.
- **Order.** A dimension's values are in the order of their first
  occurrence: by the given view order, then by the view's file display
  order (`sort_index`), then by file id, then by document order. A file in
  several views counts in the first.
- **Regions.** Per value, per file (source file id), a `Region`: the
  `doc_order` ranges of the value's entities as sorted, disjoint intervals
  with inclusive ends, overlapping or touching ones coalesced.
  `Region::union` merges the two lists, `Region::union_all` sorts and
  coalesces many once, `intersection` sweeps the two lists, `contains` and
  `splits(first, last)` search by position. The operations are tested
  against point sets in `search_query/dimensions.rs`; `splits` is also
  tested against the result sets' entity ranges in `search_query/sets.rs`. `splits` is true when an
  interval starts inside `(first, last]`, or holds `first` and ends before
  `last`; it equals the entity-range test of a result set only when no two
  intervals overlap or touch. A region is a point set: adjacent or nested
  entities of one value coalesce and hold a range together.
- **Placement.** Per dimension, per file, the entities that have a value
  are kept nested as in the document.
  `DimensionValues::values_at(file, doc_order, out)` fills `out` with the
  position in the dimension's values of every value with an entity of
  `file` containing the point, innermost entity first, each value once. An entity without a
  value is not in the chain: a point inside one lies in the values of the
  entities around it.
- **Unknown view.** A view id with no view is an error naming the id; a
  view id given twice is an error naming it.
- **View.** The built-in View dimension's values are the given views, in
  the given order, labelled with the views' labels. A view is a value by
  id and has no region; it lists its files (source file ids) in display
  order, `sort_index` then file id.

## Filters

`search_query::Filter` restricts a search to the places that lie in selected
values of the project's dimensions. `Filter::compile(project_values,
selections)` takes the loaded `ProjectValues` and `Selection`s
(dimension id, selected normalised values), and returns `None` when no
dimension has a selected value. The values of the selections of one
dimension are united.

- **Semantics.** A dimension without a selected value does not restrict.
  Within a dimension the selected values are alternatives: per file the
  kept region is the `Region::union_all` of their regions in that file.
  Across dimensions the kept regions are intersected per file. A file
  with no region in a selected dimension keeps nothing, in every view, so
  text lying in no value of a selected dimension never counts. A selected
  value no entity has, and a dimension the values do not hold, keep
  nothing. The View dimension is not part of `Filter`: the selected views
  are the `views` given to `search` and `match_words` (availability does
  take the View selection into account; see "Availability").
- **Predicate.** A row's `doc_order` range lies `Inside` the kept region
  of its file (every `doc_order` kept), `Outside` it (none) or `Split`
  by it (`Region::splits`); a `doc_order` is kept when the file's region
  contains it.
- **Rows.** `match_words` and `search` take `Option<&Filter>`; `None`
  leaves matching as without a filter. With one, matching reads only the
  rows of files the filter keeps something in, then filters each word's
  rows: an inside row stays, an outside row goes, and a split row stays
  when one of the word's occurrences is kept. An occurrence is kept when
  the `doc_order` of the text node of any character of any of its tokens
  lies in the kept region, so a word that begins in a value and ends
  outside it counts for the value. Such an occurrence counts as a whole
  (partial coverage), in the entry of every value and in both units it
  touches, even when only part of it is kept. Occurrences are read (with
  the row's spans) only for split rows. A split row that stays carries
  its kept occurrences (`MatchedRow::kept`; `None` keeps every
  occurrence), and `MatchedRow::keeps` answers for one occurrence.
- **Unit tally.** A row counts in its `unit`, and in its `last_unit` when
  its last token crosses into the next unit and one of the word's
  occurrences ends at that token — under a filter, a kept one
  (`MatchedRow::crosses`); snippets and landing apply the same rule per
  occurrence.
- **Downstream.** Only kept occurrences are used after matching. A word
  holds a row only where it has a kept occurrence, so every entry's AND
  over words (units and configured sets) sees only kept words. In a
  configured set, a split row's kept occurrences are placed one by one
  like those of a row an entity boundary splits. Snippets build places
  and links from kept occurrences only, but their context text may show
  text outside the selected values: only hits are filtered.
  `landing_marks` takes the filter and marks only kept occurrences.
- **Deadline.** The filtering loops tick their own `Clock` on the
  request's deadline, and its SQL runs under the search's `Interrupt`; a
  passed deadline is "too broad".

## Fingerprint

`search_index::fingerprint` takes the fingerprint of the index's inputs
in named **parts**, each the hex SHA-256 of one input group in a canonical
encoding (fields in a fixed order, integers fixed-width little-endian,
strings and lists length-prefixed, an optional string after a presence
byte, every row read in order). The six kinds of part, in this order:

| Part | Input group |
|---|---|
| `engine` | `ENGINE_VERSION` (bumped when the tokenization, the placement of nodes into units, the index layout, including the `src_norm` and `src_norm_case` columns, or a Unicode dependency changes); the Unicode versions of the general-category tables, case folding (`caseless`), normalization (`unicode-normalization`) and the standard library's lowercasing; `READINGS_CAP`. |
| `profile` | The resolved search profile, every rule property included (a stored default profile and an absent one hash the same). |
| `realisations` | The declaration the index is built from, stored or the TEI default: each realisation's name and places (value place and attribute, pair place and forms, optional place), and its `search.diplomatic` levels where set; a realisation's `level` is not part of it. |
| `views` | Every view by id, and whether it is searched. |
| `view:<id>` | Per searched view, by id: its name, units (`resolve_unit_model`), segment elements and bound TEI files in bind order; for a `file_based` view its chunking and its `route_map`; for a `file_driven` view each distinct pair of a window and a node one of its cells resolves to, in any file. Reloading the same driving file resolves to the same pairs. |
| `file:<id>` | Per TEI file bound to a searched view, by id: its `content_hash`. A file without a `content_hash` is an error naming it. |

The **overall** fingerprint is the SHA-256 over the parts in order: their
count, then each name and digest, length-prefixed. The build takes it
inside its transaction, before it writes, and stores the overall
fingerprint in `search_index_meta` and the parts in `search_index_inputs`.

The fingerprint and the build list views and bound files through the same
helpers, and every `view_config::resolve_*` the engine or the build calls
is fingerprinted
(`areas/access/datei/core/tests/search_index_fingerprint_keys.rs`).

## Status

The Rebuild builds a read model from empty, so in this repository a built
index is always current; the presenter loads it and checks only its
`ENGINE_VERSION` (see "Presenter search"). `search_index::status` (in
`datei-store`) compares the index with the current inputs, on
demand, inside one savepoint (a deferred read transaction when the caller
has none), so every read sees one consistent state. It reads each searched view's
`route_map`, or for a `file_driven` view its cells (`driven_cell`), and
every bound file; a web caller runs it off the async runtime. In this order:

1. **missing** — no `search_index_meta` row, whatever the inputs;
2. **current** — the overall fingerprint of the current inputs equals the
   stored one;
3. **out of date** — otherwise, with a cause per part that differs from the
   stored part or that only one side has. A bound file without a
   `content_hash` has no part and makes the index out of date.

The causes, in this order:

| Part | Cause |
|---|---|
| `engine` | search engine changed |
| `profile` | search profile changed |
| `realisations` | realisations changed |
| `views` | views added or removed, or their search inclusion changed |
| `view:<id>` | view '`<name>`' changed, by the view's current name; view #`<id>` (removed) when it is gone; one per view, by id |
| `file:<id>` | files changed: up to 5 `original_path`s by id (the id when the file is gone), then "and N more" — one cause for all files |
| — | files not loaded: the bound files without a `content_hash`, named the same way |
| — | the recorded inputs of the index are incomplete — when the overall fingerprint differs and no recorded part does, so the list is never empty |

Part names are typed once, by `search_index::Part` (`name` and `parse`). A
current or out-of-date status carries the build time, the counts and the
stored diagnostics.

`search_index::free_text_problems` names each view that sets `finder.free_text`
while the view is excluded from search or the index is missing or out of date.

`search_index::ensure_publishable` turns an out-of-date index into
`IrError::SearchIndexOutOfDate`, whose message names every cause; a missing
or current index passes.

## Reader queries

`ir::search_query` (`areas/access/datei/core/src/ir/search_query/` and
`areas/access/datei/store/src/ir/search_query/`) parses what a reader types into query words
(`parse`, pure text), expands each word to index terms (`expand_word`),
finds each word's rows (`match_words`) and, on demand, its occurrences in
given rows (`occurrences`); `results` then lists what the matched rows found
(see "Results"), with the snippets of the entries it shows (see
"Snippets"), and `landing_marks` resolves the unit a result links to into
the marks its page draws (see "Landing"). The one syntax, for the search
page, the view-scoped search and the finder's chips:

- Whitespace separates words. `"…"` makes a phrase; an unclosed quote closes
  at the end of the input.
- `\` escapes the next character, which is then ordinary (`\*`, `\"`,
  `\\`, `\ `).
- A trailing unescaped `*` marks the last token of an unquoted word or of a
  phrase as a prefix (`kell*`); a leading unescaped `*` marks the first token
  as a suffix (`*eller`); both on a word of one token mark it as an infix
  (`*ell*`) (`QueryWord::lead`, `QueryWord::trail`).
- A marker needs a non-whitespace or escaped character beside it inside its
  word or phrase (`"*eller brief*"` marks both ends; in `"* brief"` the `*`
  is ordinary). A `*` anywhere else, including directly after a closing
  quote, is an ordinary character.

Each word is tokenized by the engine's own tokenizer, form functions and the
project profile, so a query token has the same forms as an indexed one. Each
token carries `source` (NFC), `diplomatic`, `normalized` and
`normalized_case_kept`. A word that splits into several tokens (`ab-cd`,
`l'homme` under the default profile) is a phrase, as is a quoted word.

**Blocking notices** (no query runs): more than 200 characters; more than 10
words, counting the words inside a phrase; a wildcard token shorter than its
minimum (`Notice::WildcardTooShort`, naming the kind and the minimum: 2
characters for a prefix or a suffix, 3 for an infix) in the form the
matcher will compare (normalized for normalized case-insensitive,
normalized case kept for normalized case-sensitive, diplomatic for
diplomatic case-insensitive, the NFC source for diplomatic
case-sensitive); no word or standalone character at all.

**Informational notice:** the characters the profile classifies as
separators (not whitespace, not stripped format or control characters) that
occur in the query, once each in order of first appearance. The query still
runs; those characters are not indexed.

**Switches:** form (normalized or diplomatic), case (sensitive or
insensitive) and typo tolerance. Typo tolerance is effective only for
normalized, case-insensitive search (`Switches::fuzzy_effective`). A query
word of at least 4 characters tolerates 1 edit up to 7 characters and 2 above;
a transposition is one edit.

**The form decides the sequence.** Diplomatic search, case-insensitive or
case-sensitive, compares the source sequence (`dipl`, or `case_forms` over
`search_case_fts`). Normalized search compares the normalized sequence and
the source sequence's normalized forms: case-insensitive and fuzzy on `norm`
and `src_norm`, case-sensitive on `norm_case` and `src_norm_case` over
`search_norm_case_fts`. The vocabulary a word expands against is the form's
own (`search_vocab`, `search_norm_vocab`). A token expands to the term
equal to it, or by its wildcard to the terms that start with it (a range
over the term column), end with it (`substr`) or contain it (`instr`), or,
under typo tolerance, to the terms within its edit distance; a wildcard
token is never typo-tolerant. Under case-sensitive search the term's case
forms are compared the same way. Each token's terms are capped at
`MAX_TERMS` (1,000). A word's matched and used counts (`WordTerms`) are
those of its token with the most terms, so a phrase reports the token the
cap applies to. A phrase is adjacent in one
sequence. For the diplomatic form, token positions and occurrences are
positions in the source sequence, with its `spans`. For the normalized form
they are positions in the normalized sequence followed, where the two
sequences differ, by the source sequence's: a match in `src_norm` has its
position there plus the normalized sequence's token count, and its spans are
`spans` (those of a match in `norm` are `norm_spans`, or `spans` when that is
`NULL`). Matches of the two sequences that cover the same source text ranges
are one occurrence, the normalized sequence's, so a word present in both is
marked and shown once; a snippet's context never crosses from one sequence
into the other.

**Matching** (`match_words`) takes each word's terms, the `views` that limit
it, an optional `filter` and one deadline, and is row-level: a word yields the search strings it matches, enough for AND
per entry, units and narrowing. Per word it runs one FTS `MATCH`. It
compares a token's terms over the selected column of `search_fts`
(`{norm src_norm} : (…)` or `{dipl} : (…)`), or under case-sensitive
search the terms' case forms (`Term::case_forms`, the vocabulary case forms
that match the query token) over `search_case_fts` (`{case_forms} : (…)`) or,
for the normalized form, `search_norm_case_fts` (`{norm_case src_norm_case} : (…)`), each written as `case_term` writes it. The query is built only from double-quoted values
(`"` doubled), so reader text is never FTS syntax: a token's values are
OR-ed; a phrase whose tokens each have one value is an FTS phrase,
otherwise every token must have a value in the row. The `MATCH` is
joined to `search_rows`, and a `MatchedRow` names the row (id, view, file,
`segment_seq`, unit, last unit, `ancestor_mask`, `doc_first`, `doc_last`,
the kept occurrences, whether a match ends the row); its `unit` and
`last_unit` are the stored ones (a window set in a `file_driven` view, see
"Results"). Only views that exist, are searched and, with `views`, are
listed there count. With a `filter`, rows of files it keeps nothing in are
not read, and the rows of the others are then filtered (see "Filters").
For a row whose last token crosses into another unit, the word's
occurrences are read once (`MatchedRow::match_ends_row`): such a row counts
in its `last_unit` only through an occurrence ending at that token.

Row text is read only where FTS cannot decide: for **a phrase with
alternative values at a position** (a wildcard token, or a term with
several matching case forms), in the rows FTS returns. FTS takes no
alternatives inside a phrase, so it only gives rows holding a value of
every token; adjacency in order is checked on the row's tokens, in the
form column or under case-sensitive search in `case_forms`. A phrase with
one value per token needs no text: an FTS phrase is adjacent within the
row, that is within one reading.

So a phrase never crosses readings or segments.

**Occurrences** (`occurrences(conn, form, word, row_ids)`) are computed
lazily, for the few rows a display needs (snippets, marks, an entity
inside a segment). They read the given rows' form column, or `case_forms`
under case-sensitive search: a token whose term (case form) is the word's,
or for a phrase a run of consecutive tokens matching its tokens in order.
An occurrence names the row (view, file, `segment_seq`, reading, unit), its
token range and its kind, the weakest of its tokens' in the order exact,
prefix, suffix, infix, approximate.

Words are collected independently. The word with the smallest estimate (its
rarest token's summed term frequencies) runs first; each later word keeps
only its rows in the scopes where every earlier word has a row — a (view,
file) in a chunked view, the view in a `Whole` view and in a `file_driven`
view, whose windows span its files. Rows are kept only in
the scopes every word reaches, so the word order never changes them; a word
without one, or without tokens, empties every word's rows.

**The deadline** (`BUDGET`, 2 s): `expand_word` takes an optional deadline
and yields `None` once it has passed; `match_words` yields
`MatchOutcome::TooBroad`. Both are outcomes, not errors. Their Rust loops
check the deadline every 256 rows, from the first; SQLite statements stop
at it only while the caller holds the search's interrupt guard, which
installs the connection's progress handler and removes it when dropped.

**The search entry** (`search(conn, vocab, profile, input, switches,
views, filter, deadline)`) is what a reader's query goes through: parse,
expand every word, match. One deadline covers the whole query: one interrupt guard spans
expansion and matching, so the vocabulary SQL of expansion is interruptible
too. The outcome is `SearchOutcome::Blocked(notice)` (the parse's
blocking notice; nothing ran), `TooBroad` (the deadline passed in expansion
or matching) or `Matched { words, notices }`: per query word its terms (with
the matched and used counts, so an expansion the term cap cut, of any
wildcard, stays visible as incomplete) and its rows, plus the parse's informational notices.

## Results

`results(conn, form, words, listing, values, deadline)` turns a search's
matched words into what the reader sees: per view, in the project's view
order (`views` by id), its listings (`ViewResults::listings`): the view's
configured sets in their configured order, or, in a view without one, its
units. Only views that exist and are searched have rows, and a view
without entries is left out. `values` is the loaded
`ProjectValues` of the dimensions groupings group by (see "Listings and
groups").

An **entry** is listed only when every query word has a match within it
(AND per entry), and it carries no count: a listing's total is its number of
entries. The occurrences, snippets, readings and link targets of displayed
entries are computed from the rows on demand.

**Configured sets** (`search.result_sets`, see "Result sets") are each
evaluated on its own. An entity is
an element of the set's name with its attribute condition, below an element
of its ancestor name; it lies in the `doc_order` range from its own
`doc_order` to its `subtree_end`. An entity holds a match when it covers
at least one of the match's characters: it contains a text node of the
spans of the match's tokens. A match crossing an entity's boundary lies
in that entity, so in Parzival `<l><seg type="Initiale">I</seg>ST
zwiuel</l>` a search for `ist` lists the line under its line set and the
initial under its initial set, as `Verhäl<supplied>t</supplied>nisse`
lies in the `supplied` and the phrase `"Keller an"` in the
`<persName>Gottfried Keller</persName>` it ends. An entity is an entry
when it holds a match of every query word, in any reading inside it:
`ist zwiuel` lists that line but not the initial, which no match of
`zwiuel` touches. Entities of one set
may nest: each is evaluated on its own, so an outer chapter holding both
words is an entry while an inner one holding one is not, and a match inside
both counts for both. Entries follow (file in the view's display order,
entity `doc_order`). In a `file_driven` view an entity holds the words as
anywhere else, across its whole range, and is listed once per window that
one of its counted matches lies in, in window order (a match counts in
the window of its row's first token, and in the window its last token
crosses into when it ends the row, read match by match). Each such entry
links that window, its rows are those counting in the window, its snippet
shows the occurrences that lie in it, and a grouping places it by the
values of its matches in that window. "Other passages" are listed per
window the same way.

Membership reads the read model once per set, for all files at once: per file, the
set's entities overlapping the `doc_order` span of the file's rows whose ancestor mask
holds the set's element (bit 63 set counts as holding it), with the
covering index `idx_nodes_source_element_doc_order`, and the ancestor
elements around them. A row is placed by its document range: every entity
containing `[doc_first, doc_last]` holds every word of the row. Only when
an entity overlaps the row's range without containing it are the row's
occurrences read, and each is
placed in every entity containing one of the `doc_order`s of its tokens'
spans, read from the spans blob. The same per-occurrence read places a row
the filter narrowed (only its kept occurrences count) and a row a value
boundary of the grouping cuts (see "Placement" under "Listings and
groups").

**Other passages** close each configured set: one entry per segment whose
matches touching no entity of the set cover every query word (AND per
segment, across the segment's readings), loose text included, in (file
display order, `segment_seq`), shown with the label of its unit; in a
`file_driven` view, one per window its matches lie in.

**Labels**, resolved for the entries shown only:

- `{"attribute": name}` reads the attribute; `xml:id` reads `nodes.xml_id`
  without its collision suffix (`__dupN`), the id as the source has it.
- `{"child": element}` reads the entity's first child of that name as the
  search strings read text: an element the profile omits is left out, an
  element that hosts a pair place gives its first form in document order
  (text directly inside it is skipped) and an optional element its
  content; whitespace comes from the gaps load records (`ws_before`,
  `ws_trailing`) and `split` elements, not inside `formatting` content,
  and is collapsed; at most 200 characters. The child takes no rule of its
  own.
- An empty or missing label falls back to the element name and the
  entity's 1-based ordinal among the set's entities of its file, in
  document order (`persName #3`); the reader sees the unit beside it.

`results` runs under the search's deadline, with its SQL interruptible and
its Rust loops checked, occurrences and spans read by statements of 500
rows; a passed deadline gives `None`, the same "too broad" as a search.
Routes and labels are resolved only for the entries shown.

**The unit listing** (`UNITS`, id `units`, `ListingResults::unit_listing`)
is the listing of a view whose `resolve_search_result_sets` is empty, named
with the view's label: one entry per unit. A view with a configured set
has none: each set is complete through its "Other passages", so a unit
that holds hits is not missing from the view. A row counts in its unit,
and in its last unit when a match ends it (`MatchedRow::crosses`), so a
token across a chunk boundary lists both units while a match before it
lists only the first. A `Whole` view is one unit at position 0,
labelled with the view's label, so its AND spans every file. A chunk's
position is its place in the view's `chunk_orders` order, the `n` of the
reader route, and its label the stored chunk label, else `Chunk {n + 1}`.
Entries follow the display order. A chunk without a `chunk_orders` row is
**unroutable**: listed after the others, by unit, without position or
label. Styles have no say: a hit in an element styled `display: none` is
listed like any other.

A `file_driven` view's units are its **windows**: a window's position is
its place in declared order (`list_driven_windows_ordered`), its label the
`<linkGrp>`'s `@n`, else its id, and its route carries its declared id
(`UnitRoute::window_id`). A row's stored unit is a window set, which
`Routes` expands into its windows: a row counts in every window of its
`unit`'s set and, when it crosses, of its `last_unit`'s, so a hit in text
that n windows show is n entries. The AND is per window, across the
witness files the window shows.

Each entry of a configured set carries `unit_label`, the label of the unit
its link opens (the route's label); the entries of the unit listing, whose
label is the unit's, and an entry without a link (a hit in no unit) carry
none.

**Paging** (`Listing`): the overview shows each plain listing's first 10
entries (`OVERVIEW_ENTRIES`) and its total, and each grouped listing's first
10 groups (`GROUPS_PER_PAGE`) with the number of its groups, each with its
first 10 entries and its total.
`Listing::Target(Target { view, listing, group, page, groups_page })`
shows one listing on its own: the results hold its view with that listing
alone, the view's `entries_total` as in the overview. The view is the one
named by slug, or with `view: None` the first view, in view order, in which
the listing has an entry. The listing is shown:

- plain, by pages of 50 entries (`PAGE_ENTRIES`) at `page`, with the page
  number and count (`Entries::page`);
- grouped, without `group`, by pages of 10 groups at `groups_page`
  (`Groups::page`; the overview shows page 1), each group with its first 10
  entries;
- as one group of a grouped listing (`group`: `GroupKey::Value(value)`, or
  `GroupKey::NoValue` for the group of no value), its entries by pages
  of 50 at `page` (`Entries::page` of the one group shown; `Groups::page`
  is `None`).

Pages are numbers from 1 (`NonZeroU32`; absent is the first). A page past
the last resolves to the last, and the page keeps the number asked for in
`resolved_from`.

What the target names that its view does not have is reported in
`Results::unknown_target`, from the view's configuration and the given
dimension values, whether or not the search found entries there:

- `UnknownTarget::Listing`: no listing of the view has the id (`units` is
  a listing only of a view without a configured set); the results are the
  overview;
- `UnknownTarget::Group`: the listing is plain (not grouped, or its
  grouping's values were not given), or its grouping dimension has no such
  value (`""` is the value of no group, so `Group("")` is the group of no
  value asked of a plain listing); the group is dropped with its `page`
  and the listing shown on its own.

A group of a value the grouping has but without an entry in this search
shows the listing's page of groups, without a report, as after a filter
change that empties the group. A listing without an entry in this search
gives the overview, without a report.

**Incomplete:** `capped` lists each word whose term cap dropped terms,
with its matched and used counts; then `incomplete()` holds and every
total is a lower bound ("at least N"): `ListingResults::at_least` is set
on every listing, and the numbers of its groups and of the view's one
listing are lower bounds with it.

**Unit hits:** `unit_hits(conn, view, label, words, deadline)` gives the
display positions of the units of one view in which every query word has a
row counted, as the unit listing counts them (a row crossing into the next
unit counts in both; a `Whole` view is position 0; a `file_driven` row
counts in every window of its window set). For a chunked view the position
is the `n` of `/chunk/{n}`; for a whole and a file-driven view it is the
position in the unit listing. A unit without a position is left out. It is
`None` when the deadline passed.

## Listings and groups

A **listing** (`ListingResults`) has an `id`, a `name` (a set's name; the
view's label for the unit listing), the number `total` of its distinct
entries (REQ-6.4) and `at_least`. A view's `entries_total` is that number
when the view has one listing — its unit listing or its one configured set
— else `None`, also when only one of several configured sets found
entries, so the view's number does not come and go with the query. Its `content` is
`Content::Entries` for a plain listing, or `Content::Groups` for a grouped
one; a plain listing carries `Entries { total, page, items }`, a grouped
one `Groups { total, page, items }`, each group carrying `Entries`.

**Grouping.** A configured set's `grouping`, and a unit listing's
(`search.unit_listing`), name a dimension. A listing is grouped when
`results` is given the `ProjectValues` holding that dimension; without it
the listing is plain. A **group** is one value of the dimension, headed by
its display label, with the entries that lie in it. The group of no value
comes last.

**Placement.** An entry lies in a group — a value, or no value — when its
**counted occurrences** lying there include one of every query word, the
same AND that found the entry: a group never holds an entry its own
occurrences do not satisfy. An entry in several groups is in each and
counted once in the listing's total, and in each group's; an entry whose
words meet only across groups lies in none, and is counted in the
listing's total alone. An occurrence is counted when the filter keeps it
and it lies in the entry:

- in a configured set, the occurrences that put the word in the entry (the
  tally of the entry's membership): in an entity those with a character in
  its range, in "Other passages" those touching no entity of the set; an
  entry listed for a window of a `file_driven` view, of those the ones
  lying in that window;
- in the unit listing, those of the rows counted in the unit: all of a row
  starting in it, of a row whose last token crosses into it the occurrences
  ending at that token.

In an entity's entry an occurrence lies in the values of the text nodes of
its tokens that the entity contains, taken together; in a segment of "Other
passages", in those of all its tokens' text nodes. Either way it lies in no
value when none of those nodes lies in one.

An occurrence lies in the values of the entities of the dimension that
contain any of the `doc_order`s of its tokens' text nodes
(`DimensionValues::values_at`; partial coverage counts, as for filters).
A row is placed without reading text unless a value boundary cuts its
range (`DimensionValues::splits`: an entity with a value starts or ends
inside `[doc_first, doc_last]`) or, in the unit listing, its last token
crosses into a listed unit: otherwise all its occurrences lie in the values
of its first point, and the row's placement reads occurrences and spans
only for those rows, in the same pass as the rows an entity boundary of the
set splits. A row reaches the unit its last token crosses into only through
an occurrence ending that token, whichever way it is placed. A configured
set places during membership (an entry's groups are `Member::values`); the
unit listing places each unit
over its rows (`groups::unit_values`). Every entry is placed, not only
those in the groups shown, because a group's total and the number of groups
count them all.

**Order.** Groups follow the listing's entry order: a group's place is that
of its first entry. In the unit listing that is document order (the view's
file display order, then document order); in a configured set the entities
come first, then its "Other passages", so a group whose first entry is an
"Other passages" segment follows every group with an entity, wherever the
segment lies. Within a group, too, a set's entities precede its "Other
passages". Groups whose first
entry is the same entry follow their values' order in the dimension (the
order of first occurrence). The group with no value is last whatever its
first entry.

**Cut.** A grouped listing shows a page of 10 groups (`GROUPS_PER_PAGE`;
the first in the overview) in the order above, and `Groups::total` is its
number of groups; the group with no value, being last, is on the last
page. Each group shown, like a plain listing, shows its first 10 entries
(`OVERVIEW_ENTRIES`); a group's `total` is its number of entries
and, like the listing's and the number of groups, a lower bound when
`at_least` is set. Routes, labels, snippets and targets are built only for
the entries shown (at most 10 x 10 on a page of groups, 50 for one group);
an entry shown in a group is built for that group, from its occurrences
lying in the group's value, or in no value (see "Snippets"), so an entry in
two groups shows each group its own hits and links to them. Every page
places all entries, so the group order and the numbers are the same on
every page.

## Snippets

`results` gives each entry it shows one **snippet** (`Snippet`): plain text
around up to 3 (`PLACES_PER_SNIPPET`) **places** of the entry, each place
one occurrence, built only for the entries shown, under the search's
deadline. An entry also carries the readings of its places (`readings`) and
its link target (`target`).

**Which places.** They come from the entry's own rows, read lazily in row
order, 16 rows at a time, until a word has 3 occurrences that are not
approximate: in the unit listing, the rows counted in the unit (of a row whose last
token crosses into it, the occurrences ending at that token, so a token
across a chunk boundary is shown, marked, in the entries of both units);
for an entity, its rows' occurrences covering one of its characters; for a
segment of "Other passages", the occurrences touching no entity of the set;
for an entry listed for a window, of those the ones lying in the window;
for an entry shown in a group, of those the ones lying in the group's
value, by placement's rule — one of the text nodes of its tokens (for an
entity, of those inside it) lies in an entity with the value; in the group
of no value, none does. For a value, its rows are first narrowed to those
whose range meets one of the value's entities in their file, so the rows
of other values are not read. Placement puts an entry in a group only
through such occurrences of every word, so every word has an occurrence
to show in each group the entry is shown in; which of them a snippet
shows follows the rules below.
Each word's first occurrence comes before any word's second, so several
words are each shown before one repeats; exact and prefix occurrences come
before approximate ones, then document order. An occurrence found for two
words is one place. That order is the places' rank.

**Display order.** The places chosen are shown in the view's file display
order (the files' `sort_index`), then document order (row, first token).

**Windows.** A context snippet gives each place a window: `tokens` tokens
before and after it, clipped at the string. Places of one row (one reading
of one segment) whose windows overlap, touch or lie at most 3 tokens apart
share one window. Windows that do not merge (those of different rows or
readings, and those of one row more than 3 tokens apart) are each written
from their own row and joined by `…`; `…` also stands at the start and end
of the snippet where its window cuts the string.

**Cap.** A context snippet shows at most 300 characters, `…` included, as
Unicode scalar values. While it shows more and has more than one place, the
lowest-ranked place is dropped and the snippet written again, so no word's
only place goes before another word's second; a single place stays whole
with its context.

**Text.** A snippet is built from each place's own search string: each
token as the source characters of its spans (the stored `text_value`, as
stored — NFD stays NFD, `ſ` stays `ſ`) or, where the sequence holds an
attribute's value for it, the value (see "What a snippet shows"), the spans of
one token joined without a gap (`tier<lb break="no"/>ra` gives `tierra`). Between two
tokens, the source characters between them in the matched reading:

- in one text node, the characters between the two spans;
- across text nodes, the rest of the first token's node, the text nodes
  between them that belong to the string's own content (punctuation, as
  the tokens hold none), the start of the second token's node, and the
  boundary: the set's `line_break` at the first **line break** between
  them — an empty element whose rule is `split` and whose name some rule
  of the profile makes `join`, an element the edition breaks lines with,
  joining or not (under the default profile `lb`, `pb` and `cb`, not `gap`
  or `milestone`), counted only in the string's own content — with the
  text before it in the source before the separator and the text after it
  after (`foo<lb/>"<hi>bar</hi>` gives `foo / "bar`); one space for each
  gap between them that is a word boundary in the string's content
  ([`whitespace.md`](whitespace.md)), so none for a gap directly inside
  `formatting` content or before a form of the other token sequence; and one space after the punctuation
  when no whitespace separates the tokens.

A node between the two tokens belongs to the string's own content unless
an element around it that also lies between them is left out of the
string: an omitted element, an element hosting a pair place that holds text
directly, a form the string does not take, a form of the other token
sequence (`sic` for a normalized match, `corr` for a source match) or an
optional element the string leaves absent. The string's reading labels
decide: a form lying between the tokens with its variant point is taken when
it is the only form of that point the labels name; an optional element
diplomatic search finds is present when the labels name every optional element
of its name present, and one it does not find is present in the normalized
sequence. So `alpha<del>,</del> omega` shows `alpha, omega` in the string where
`del` is present and `alpha omega` where it is absent,
`alpha<supplied>,</supplied> omega` shows `alpha, omega` for a normalized match
and `alpha omega` for a source match, and a
comma inside the taken reading of a `choice` or `app` is shown. Where the
labels cannot tell, the text is left out.

Whitespace runs are collapsed to one space. Before the first and after the
last token, a snippet that does not cut the string there shows the
punctuation of the first token's node before it and of the last token's
node after it, edge whitespace trimmed.

Text of forms the string does not take, of optional elements it
leaves absent and of omitted elements never appears: only the string's
content is shown.

**Modes.** *Context* writes the windows above, with `…` (`ELLIPSIS`) and
a space where it cuts the string. *Element* shows the entity's text in the
matched reading — the string's tokens inside the entity, each with its
spans inside it — when the display-first place lies entirely inside the
entity, no neighbouring segment of the file has text inside the entity
(segments follow document order, so then the entity lies in one string) and
the text has at most `max_chars` characters; every hit of every query word
entirely inside the entity — under a group, every one lying in its value —
is marked, those not among the ranked places too, and places outside it are not shown, and the 300-character cap does
not apply. The link and the language come from the display-first ranked
place. Otherwise a context snippet with
8 tokens. The unit listing
shows context with 8 tokens and a space at a line break; "Other passages"
shows context with 8 tokens and its set's `line_break`; a set whose
snippets are `off` shows none, in its "Other passages" too.

**What a snippet shows.** A snippet shows its whole window, context and hits,
in the token sequence that matched, whatever levels the searched view selects
and whether the view substitutes a form: no level of the view is read. A hit
in the source sequence shows the source sequence, a hit in the normalized
sequence the normalized one, and a window never crosses from one into the
other. The window is the text of that sequence, by the routing the index is
built with (`realisation::form_target`, `optional_target`, `meet` and
`value_route`, called by the walk and the snippets alike):

- a form of a pair place is shown in the sequences it enters: `sic` in a
  source-sequence snippet, `corr` in a normalized-sequence one, never both;
- an optional element's content is shown in the sequence that reads it;
- an element with a value place whose attribute it carries shows the
  attribute's value, written once in place of its content, in the sequence
  that holds the value and not the content (the normalized sequence where
  diplomatic search finds the `text` level; the source sequence where it finds
  the attribute's level but not `text`); in any other sequence it shows its
  content. Where the source sequence holds both, it shows the content, and a
  hit on the value is shown there as a hit on the content. Where the
  attribute is empty, or nested in a form or an element with a value, the
  content is shown by the sequence that reads it and no value is used.

A sequence may hold the same characters twice (`und` in `und und`), but no
element's text is written twice. Only the tokens a place covers are marked;
several hits in one window are each marked.

**Marks** (`marks`) are ranges of the snippet text in Unicode scalar values,
one per token of every shown place: exactly the text shown for it, whatever
form the query compared (`hase` in normalized form marks `Haſe`); where an
attribute's value is written as it is, a token of it marks its word of the
value, and the whole value where the words cannot be told. A mark is `approximate` when every place
covering its token was found by typo tolerance. The text keeps logical order,
right-to-left scripts included.

**Link target.** An entry's `target` is the occurrence and route its link
opens (`OccurrenceId`: the row and the first and last token positions,
inclusive): the display-first place of its snippet that lies in a unit,
with that unit's route. In the unit listing the route is always the entry's own
unit: the place can be a token crossing in from a row starting in the
previous unit, and the landing in this unit marks it too. An entry listed
for a window links into that window too. In any other entry of a
configured set the unit is that of the place's row's first token, which
can differ from the entry's (an entity spanning chunks). An entry of a set whose
snippets are off has the first hit of its rows in display order (read row
by row until the first occurrence the entry's scope keeps), found for the
entries shown only. An entry whose place lies in no unit has no target.

**Readings.** An entry's `readings` are the union of its shown places'
readings, in display order. A place's readings are those of the string
whose content holds its first text node, the outer first: each ancestor
that is a form of a pair place whose forms enter the same sequence (element,
`reading`, `@wit`) or an optional element (element, `present`), as the string's
labels name it.

**Language** (`lang`) is the `xml:lang` of the nearest element around the
display-first place's first text node that has one; an empty `xml:lang=""` names
no language.

## Search URLs

A reader search is stated entirely by its URL. `areas/access/datei/web/src/presenter/search_url.rs` holds
the one request model (`SearchRequest`) that writes a search as a URL and
reads it back: the search path `{base}/{shortcode}/search` with its query string
(the overview, a listing or group shown on its own, its pages) and the
landing URL of a result. Search URLs are built and read only there.

| Parameter | Values | Default |
|---|---|---|
| `v` | contract version `1` | always written; missing means `1` |
| `q` | the query as typed | always written, empty when absent |
| `syntax` | `simple` | `simple` |
| `form` | `dipl`, `norm` | `dipl` |
| `case` | `0`, `1` | `0` |
| `fuzzy` | `0`, `1` | `0` |
| `scope` | the view slug of a view-scoped search | the project search |
| `in` | the target's view slug | the first view where the listing has an entry |
| `set` | the target: a listing id (a configured set's, or `units`) | the overview |
| `group` | a value of the listing's grouping; empty: the group of no value | the listing |
| `page` | the target's page of entries: `1`, `2`, … | `1` |
| `gpage` | the target's page of groups (with `group`: the page it is on) | `1` |
| `hide`, `hide-slot`, `pane`, `panel`, `toc-open`, `datei-{name}` | the scoped view's reading state, the unit route's own parameters (view-scoped search only) | none |
| `view` | a view slug; repeatable: the View filter | every view |
| `closed` | a filter id; repeatable: that filter group shown closed | unset |
| `open` | a filter id; repeatable: that filter group shown open | unset |
| `f.<id>` | a value of the dimension `<id>`; repeatable: a filter | no selection |

`SearchRequest` holds the switches, `scope`, `carried`, `views` (the View filter),
`open` and `closed` (the filter groups the reader opened or closed; an id in
both is closed), `filters` (per dimension id its selected values) and `target`
(`TargetRequest { view, listing, group, page, groups_page }`, the
`in`/`set`/`group`/`page`/`gpage` parameters), which
`TargetRequest::as_listing` turns into the query layer's `Target`.

**Carried reading state.** A view-scoped search started from a unit
carries that unit's reading state: `hide`, `hide-slot`, `pane`, `panel`, `toc-open` and the
reader toggles (`datei-{name}`) the unit's form sends, which are its
non-default ones, in the names and values `CarriedQuery` writes. The scoped search form holds them as hidden inputs, so
the plain and the Datastar popover submit send them. `SearchRequest::carried`
reads and writes them, only when `scope` is present (the project search
carries none, whatever its URL says), right after `scope`; so the search
page's links and form, the popover's links and a result's landing URL keep
them, and the landing renders with that state through the normal unit path
and "back to results" returns to it. At most `MAX_CARRIED` (32) of them are
read — the three fixed names first, then the toggles in the remaining
budget — and `MAX_PAIRS` counts them. Values are carried as given in the
URL, whatever they hold; the unit route canonicalises them on landing. A
carried name takes its last value, as on the unit route.

**Writing.** Parameters appear in the table's order: the single ones (with the carried reading state after `scope`), the
target's, then the View selection (`view`), the group states (`closed`, `open`)
and the filter selections by dimension id, each id's values in turn; views,
ids and values by code point, each once. The selections and group states
come last so that a query string cut at the pair cap loses only those,
never the target. Every parameter but `v` and `q` is written only
when it differs from its default, so one search has one URL; `in`,
`group`, `page` and `gpage` are written only with `set`, and `group`
also when empty. `fuzzy` keeps its value when the other switches make it
ineffective (diplomatic form or case-sensitive). One function
percent-encodes: every byte outside `A-Z a-z 0-9 - . _ ~`, so a space is
`%20` and `+` is `%2B`.

**Reading** parses the raw query string and never rejects a request. `+`
is a space; `%XX` is a byte; a `%` not followed by two hex digits stays a
literal `%`; bytes that are not UTF-8 become U+FFFD. Unknown parameters are
ignored. A single-valued parameter keeps its first value; `view` and every
`f.<id>` keep all theirs, each once. A filter value and a `group` are
normalised as dimension values are (`normalise_value`: whitespace runs
collapsed to one space, trimmed). An empty value counts as absent, but for
`group`, where it is the group of no value (an empty value is no value of
any dimension). The rest come back as notices (`UrlNotice`), beside the
request:

- an unknown `v` reads as version 1, an unknown `syntax` as `simple`, each
  reported;
- a value a switch cannot take (`form`, `case`, `fuzzy`), a `scope` or a
  `view` that is no view slug (each `view` value once), and a `page` or `gpage` that is not a
  whole number of at least 1 leave the default and are reported
  (`InvalidValue`); a page beyond `u32` reads as the largest, for the
  results to clamp. A `set` outside `[a-z0-9-]+`, or an `in` that is no
  view slug, is reported and drops the target with its parameters;
- an `f.<id>` whose `<id>` is no dimension id (`[a-z0-9-]+`, not `view`)
  is ignored and reported once per name (`InvalidFilter`);
- `in`, `group`, `page` and `gpage` without `set` are ignored and reported
  (`WithoutTarget`);
- input is bounded: only the first 512 pairs are read (`MAX_PAIRS`; the
  single parameters, a View selection of 50 views and 8 filter dimensions
  of 50 values fit, checked when compiling), the rest is reported as one
  `QueryTruncated` notice; a raw
  name or value over 4 KB is read cut to 4 KB (on a character boundary). A
  cut `q` is still longer than any query the search accepts, so the search
  reports it as too long; a cut switch value is invalid and reported, a
  cut view slug names nothing searched.

A notice carries the parameter name and at most 32 characters of the value
(`clip`: control and bidirectional formatting characters left out, cut on a
character boundary). The value is attacker text: a renderer shows it
HTML-escaped, never raw.

`search_url` checks only the syntax of what a URL says. Whether a view, a
listing, a group or a filter value names something searched is for the
service and the results to decide.

**Hrefs.** Every link of a results page is a `SearchRequest` derived from
the page's own, written by `search_href`, which only the page model calls
(see "Page model"):

- `toggle_filter(id, value)`: exactly that value switched in or out — with
  the id `view` (`VIEW_DIMENSION_ID`) a view slug of the View filter, else
  a dimension value, normalised as when read (a filter left without values
  is removed); `clear_filter(id)`: that selection removed. Each keeps the
  target (listing and group) and sets its pages back to the first;
- `show_all(view, listing)`: the listing on its own, first page;
  `show_group(view, listing, group)`: the group (normalised; `""` the group
  of no value) on its own, first page, keeping the page of groups of the
  same view and listing it is shown on;
- `on_page(n)`, `on_groups_page(n)`: a page of the target's entries or
  groups;
- `overview()`: back from a target — from a group to the page of groups it
  is on when that is past the first, else to the overview.

**Landing URL.** A result links to its unit's URL as the presenter builds
it (`{base}/{shortcode}/{view}/chunk/{n}` for a chunk, `{base}/{shortcode}/{view}?w={id}`
for a window, by its declared id), followed by `build`
and `hit`, then the search parameters (target and filters included), all in
the one query string, so a cut at the pair cap loses only selections:

- `build` — the first 12 hex characters of the index fingerprint the result
  comes from;
- `hit` — `{row}.{first}-{last}`: the `search_segments` row and the
  inclusive token positions of the occurrence; positions are `u32` with
  `last - first` at most 200 (`MAX_HIT_SPAN`: an occurrence has at most
  one token per character of the longest query).

A `build` or `hit` in another shape is dropped and reported. The build is
taken only from a lowercase-hex fingerprint of at least 12 characters. The
unit URL passed to the landing builder carries no fragment, and a trailing
`?` or `&` on it is dropped before the parameters join; a result's link
adds the hit's mark id (`#hit-{row}-{first}-{last}`) as its fragment. Read
back, a landing URL yields the search request ("back to results": its URL
is the results URL the reader came from) and the build and hit.

**Reserved names.** The unit route reads `w`, `at` and `n` (unit address), `hi`,
`elem`, `attr` and `attr-value` (highlighting) `hide` (hidden columns), `hide-slot` (hidden slots)
`panel` (the panel beside the text), `toc-open` (its opened groups), `pane` (`off`: the image pane hidden),
`image` and `viewer` (the image a viewer shows, never carried; [images.md](images.md), "The route of an
image") and `focus` (the id of the element the
page autofocuses), the `find.` namespace (the finder) and the `datei-`
prefix (reader toggles). A view-scoped search reads and writes the
unit's `hide`, `hide-slot`, `pane`, `panel`, `toc-open` and `datei-{name}` names as its
carried reading state. None of these is a search name or in the `f.`
namespace. But `param(…)`
conditions in the configuration read the whole query map and may name ANY
key, so the search names `v`, `q`, `syntax`, `form`, `case`, `fuzzy`,
`scope`, `view`, `in`, `set`, `group`, `page`, `gpage`, `build` and `hit`, and every
name starting `f.`, are reserved: a `param(…)` condition naming one of
them reads the search's value on a landing URL. A `param(focus)` condition
reads the focus the request names.

**Duplicates.** The single-valued search parameters are first-wins. The
carried names are last-wins, as on the unit route, whose parsers read a
`Query<HashMap>`. The names do not overlap, so each family keeps its own rule.

## Landing

`landing_marks` (`areas/access/datei/store/src/ir/search_query/landing.rs`) resolves a landing URL
to the marks its page draws: the unit at the URL's display position of
the path's view, and every occurrence of every query word in it
(`LandingMarks`). An occurrence (`MarkedOccurrence`) is an `OccurrenceId`
(`search_segments` row and inclusive token positions), the ranges
(`MarkRange`: a text node's `nodes.id` and a range of its `text_value`, in
Unicode scalar values) of every span of its tokens in document order, and
whether it is approximate: every word that found it found it by typo
tolerance. A token split by markup has several ranges. Ranges of
different occurrences can overlap on one node (a phrase and one of its
words); the renderer draws their union.

**Levels.** Landing reads the toggle levels of the request from the unit
URL's parameters, as the page does (`CarriedQuery::realisation_for`), and
marks what the page shows at them. Inside displayed text only the hit is
marked. A hit in a form the page does not display as text marks the place
element instead (`RealisationRender::host_of`): the element whose form
the selected level leaves out (a form of a pair place at another level,
an optional element at level `none`), the element that carries the
attribute the hit lies in, or the element a view substitutes a value for.
The outermost such element is the host; the walk up from the hit ends at
the first `lb`, `pb`, `cb`, `milestone`, `gb`, `anchor`, `note` or `ptr`
above it, whose text is not the outer element's. The host's mark is one
range per text node inside it that is not inside one of those kept
elements. A replaced text keeps its substituted range: the whole value
written on the page, keyed on the node the substituted text carries, the
first text node of the element's content ([`viewer.md`](viewer.md), "Text
from an attribute"). A host without a text node is marked by its own id.

The unit is found by the rule of the results' routes (the position in the
view's `chunk_orders` order, or in a `file_driven` view the window at that
position in declared order). A `Whole` view's one unit is at position 0.
The query runs as a search of the path's view, and an occurrence is in the
unit by the snippets' rule for a unit: all occurrences of a row starting
in it and, of a row whose last token crosses into it, those ending at that
token. A token across a
unit boundary is so marked in both units, with all its spans. `None` is
returned for a blocked or too broad query, a query that finds nothing in
the unit, a position that is no unit of the view and a passed deadline.

**Order and cap.** Occurrences are ordered by row id, then token
positions (row ids follow the build's walk: views by id, files in bind
order, then segments). At most
`MAX_MARKED_OCCURRENCES` (1000) are marked: the first in that order; the
requested one is always among them. `capped` is set when later rows or
occurrences were left out; rows after the cap are not read.

**The hit is a selector.** `hit` (an `OccurrenceId`) selects the
occurrence with exactly that row and token positions among those found; it
is then first and `requested` is true; the rest follow in the order above.
A `hit` that is no occurrence of the unit (a missing row, a row of another
view or unit, positions outside the row or matching no occurrence) changes
nothing: `requested` is false and the marks are those of a landing without
a `hit`. It triggers no query of its own, so a URL probes no row id. A
requested mark carries `autofocus`, so the browser focuses it on load; the
reading page that carries it renders no other `autofocus`.

An entry's link opens the `route` and `occurrence` of its `target` (see
"Snippets", "Link target").

**Service.** `SearchService::landing` runs `landing_marks` under the same
slot and budget as a search, with the search's filters validated and
compiled as the results compiled them, so only the occurrences the results
counted are marked. It answers `Ok(None)`, running nothing, when the
landing's `build` is not the project's current build (a bookmark of an
older build shows its unit without marks), when the path's view is not a
searched published view (the `view` parameters are not read) or when `q` is
empty; and marks nothing when the deadline passes while the filters are
compiled. An `Err` (`Busy`, `Internal`) means the caller shows the unit
without marks.

### Availability

`search_query::Selected::new(project_values, views, selections, deadline)`
compiles a request's selections once: per filter with a selection the
region it keeps (a selected view: all of its files, whole; a dimension:
the union of its selected values' regions). `Selected::filter()` is the
`Filter` the search runs with (the dimensions' regions intersected;
`Filter::compile` is the same without views), and
`Selected::availability(project_values, filters, deadline)` says which
options of the View filter and of the `filters` (the filter dimensions) a
reader can select: `Availability`, per view of `ProjectValues::views` and
per filter in the order given (`FilterOptions`: the dimension's id and,
per value in order, whether it is available; no options for a dimension
the values do not hold). It is structural, not result-based, and needs no
query: an available option can still find nothing for the current query.

- **Joint.** An option is available when its region shares a `doc_order`
  (`Region::intersects`) with the region every *other* filter with a
  selection keeps: the intersection, per file, over those filters of their
  kept regions. A selected view keeps all of its files; a view's option is
  available when one of its files keeps something, whatever part of the
  file the view searches. Pairwise checks would differ: an option can meet
  each of two selections without meeting both together.
- **Own selection.** A filter's own selection does not restrict its
  options, so its other values stay selectable (OR within a filter).
- **Contradictions.** Each filter's options are computed against what the
  other filters keep, so selections that keep nothing together make each
  other's selected options unavailable. They stay selected, and the search
  runs as it stands (usually finding nothing).
- **Cost.** In memory over the loaded regions, under the request's
  deadline (`None` past it). What all but one filter keep is met from the
  filters before and after it, so each filter is intersected a few times,
  not once per other filter. Measured (release, M1): 0.2 ms for three
  filters of 50 values over 2,000 files (the ignored test
  `availability_of_three_filters_of_fifty_values`); 183 ms for compiling,
  the availability and the filter together in the densest case, eight
  filters of 50 values each in all of 4,500 files, every value selected.

## Presenter search

`areas/access/datei/server/src/search_service.rs` is what the presenter runs a reader search on;
`areas/access/datei/web/src/presenter/search_page.rs` makes the page model of its answer.

- **Shared once.** When a project's read model is built and the project is
  loaded for serving, its `ProjectSearch` is loaded once: the vocabulary, the search profile, the
  `Build` of the stored fingerprint and the searched views (in view order,
  each with its configured result-set ids), the project's dimensions and
  their values in the searched views (`load_dimension_values`,
  `ProjectSearch::values`). Every search of the project shares it.
- **Filters.** A filter names a dimension whose `filter` is set; any other
  id (a grouping-only dimension included) is ignored and reported
  (`FilterUnknown`), and so is a value that is no value of the dimension in
  the searched views (`FilterValueUnknown`), before anything else reads the
  request, so no link of the page carries them. The rest compile into the
  `Filter` the search runs with; the loaded values also group the
  listings. `ProjectSearch::canonical` clears the View filter in a
  view-scoped search, when the project has one searched view or when every
  searched view is selected; the request and every link of a results page
  go through it.
- **Options.** Every page but a failure carries the request's
  `Availability` for the View filter and the filter dimensions in
  configured order — in a view-scoped search, for its scoped filters (see
  "Availability"; `ProjectSearch::offered_filters` gives each offered
  filter with its dimension, its values and the values it offers) —
  computed in the request's slot before
  the search, from the same `Selected` as its filter; a deadline passed
  before they are known is `Busy`. A filter value is matched exactly against
  the loaded values, which are cut to 4,000 characters (`VALUE_CHARS`).
- **Project search.** A project has search when its index is built and at
  least one view is searched and published. The searched views are those
  of `search_query::searched_views`: those not `search.exclude`.
  Published means marked `view.published` (`published` in the
  configuration document). A
  project whose index fails to load, or was built by another engine
  version, stays without search.
- **Views and targets.** A `view` that is not a searched view is ignored
  and reported (`ViewNotSearched`, the slug cut as a URL notice's value);
  so is a target whose `in` is none,
  with its group and pages (a view named by both is reported once). A
  target whose `set` names no listing of its `in` view — without `in`, of
  the selected views; a configured set, or `units`
  in a view without configured sets — is ignored and reported
  (`ListingNotFound`) with its group and pages. A target whose `in` view is
  outside the View selection is kept; its listing has no entry among the
  searched views, so the page is their overview. A kept target is the
  `Listing::Target` of the results (see "Paging"): in its `in` view, else
  in the first selected view in which the listing has an entry; where it
  has none, the page is the overview. What the results find missing
  (`Results::unknown_target`) is reported the same way: a listing as
  `ListingNotFound` (once), dropping the target; a group as
  `GroupNotFound` (`""`: the group of no value asked of a listing that is
  not grouped), dropping the group and its page. A search covers only the searched
  published views, and only the selected ones when `view` is set: the
  matching starts from those views, so the others cost no budget.
- **View-scoped search.** A searched published view whose
  `search.scoped_label` is not blank has a view-scoped search: the project
  search restricted to the view, stated by `scope=<view slug>`. Its label
  and scoped filters (see "Dimensions") are resolved when the project's
  search is loaded (`SearchedView::scoped`, `ScopedSearch`), each filter
  with the values present in the view: those whose regions lie in one of
  the view's files, whatever part of the file the view searches, and so
  is `search.scoped_result_name`, what one of its results is (e.g. "a
  letter"), which only its help shows and which needs
  `search.scoped_label` (`apply_view` refuses it without). These keys
  are read at query time and are not part of the fingerprint. In a
  view-scoped search:
  - the search, the options and a target without `in` cover only the
    scope's view; a target whose `in` is another view is ignored and
    reported (`ViewNotSearched`);
  - `view` is ignored, unreported: the scope replaces the View filter;
  - the filters are the scoped ones, in their configured order, each
    with the values present in the view; another filter is
    `FilterUnknown`, another value `FilterValueUnknown`.

  A `scope` naming no view with a view-scoped search (no label, not
  searched, not published, no view) is dropped: the page is the project
  search, headed "Search".
- **Empty query.** A query that is empty after trimming runs no search, but
  takes a slot for the options of its filters.
- **At most 4 searches at once** (`MAX_CONCURRENT_SEARCHES`); further ones
  wait in arrival order. The wait counts toward the 2 s budget: a search
  that cannot get a slot or a pooled connection in time, or whose budget
  is used up by the wait, is the service's `Busy` outcome, for an HTTP 503
  answer with `Retry-After: RETRY_AFTER_SECS` (2). A pool that has no
  connection and cannot open one is an internal failure, not `Busy`.
  A slot is held until its search's blocking work has ended. The cap is an
  internal optimization at the measured sweet spot between latency and
  memory per search (382 MiB peak at 4 readers). It is not a resource or
  fairness policy; those belong to the infrastructure.
- **Read path.** Connections open through a `mode=ro` URI. Every pooled
  connection sets `temp_store = MEMORY` (a file temp store fails in the
  container's tmpfs), maps up to `mmap_size = 2147418112` bytes of the file
  (the bundled SQLite's ceiling; the mapped pages are one copy per file,
  shared by every connection) and keeps a page cache of
  `cache_size = -8000` (8 000 KiB) of its own for the rest.
  The caller passes the file's `JournalMode`; activation opens every read
  model it built as `Rollback` (the build finishes the file in rollback
  journal mode, with no sidecar left). `Rollback` opens `immutable=1` and is
  read as it was at start; its pool keeps its connections, so none reopens
  the path, and new data takes effect at the next start, which builds the
  read model again.

### Page model

`search_page::page_model(project_slug, project_search, search_page)` is
what a results page shows, every link built, for a renderer to lay out
without deriving anything (`PageModel`):

- **Query.** `q` as typed, `form`, `case` and `fuzzy` (`FuzzyModel`: the
  switch's `value`, kept whether or not it applies, and whether it is
  `effective`).
- **Filters** (`FilterModel`: `id`, `name`, `options`, `clear_href`). The
  View filter comes first (id `view`, named by the project's
  `view_filter_label`, else "View", its options the searched
  views' slugs and labels), only in the project search of a project with
  more than one searched view; then each offered filter with an offered
  value (`ProjectSearch::offered_filters`): in the project search each
  filter dimension with its values in the searched views, in configured
  order; in a view-scoped search its scoped filters with their values in
  the view. An option (`OptionModel`) carries its `value`, `label`,
  whether it is `selected` and `available` (see "Availability"), and a
  `toggle_href` that switches exactly it, present when it is available or
  selected: a selected option shows selected whether or not it is
  available. `clear_href` is present when the filter has a selected value.
  The model's links are the canonical URLs, carrying no place.
- **Links.** Every search link of the page is built here, the only caller
  of the crate-private `search_href`: the canonical URL of a request
  derived from the page's own, through `ProjectSearch::canonical`,
  so selecting every view links to the URL without a View selection. A
  filter's toggle and clear keep the target (listing and group) and start
  its pages over.
- **State** (`PageState`): `NoQuery`, `Blocked` (its reason is among the
  notices), `TooBroad` or `Found`.
- **Notices** (`NoticeModel`), each once, in order: those of the request
  (URL notices, then what validation and the results dropped), then those
  of the query (its blocking reason, or the separators not indexed). A
  filter name that is no dimension id reads as `FilterUnknown` with the id
  after `f.`; every target parameter without `set` reads as one
  `PageWithoutTarget`; a value unknown to a filter carries the filter's id
  and name (`FilterValueUnknown`).
- **Incomplete words** (`IncompleteWord`): per word whose term cap dropped
  terms, the word as typed (its tokens joined by spaces, a prefix with its
  `*`; `ProjectSearch::query_words`) with the matched and used counts.
- **Results** (`results`, with `Found`): per view with an entry
  (`ViewModel`: `slug`, `label`, `entries_total` of its one listing) its
  listings (`ListingModel`: `id`, `name`, `unit_listing`, `entries_total`,
  `at_least`, `content`). A plain listing's content is `EntriesModel`; a
  grouped one's `GroupsModel` (`total` groups, the groups shown, their
  `page` of groups — `None` for one group shown on its own — and, for the
  listing shown on its own, its `overview_href`), each group
  (`GroupModel`) with its dimension's id and name, its `value` (`None`: the
  group of no value) and its `EntriesModel`. An `EntriesModel` holds its
  `total`, its entries, `show_all_href` when it has more than ten and is
  not shown on its own (the listing on its own, or the group on its own
  keeping its page of groups), and, shown on its own, its `page`
  (`EntriesPage`: the `PageLinks` and `overview_href`, back to the page of
  groups a group is on past the first, else to the overview). `PageLinks`
  carry the number, the count, `resolved_from` (a page asked for past the
  last) and the previous and next links; the next page of groups of the
  overview shows the listing on its own.
- **Entries** (`EntryModel`): `label` (the entity's label; the unit's in the
  unit listing and for "Other passages"; `None` for a unit in no reading
  route), `other_passage`, one `link` — the
  landing URL (`{base}/{shortcode}/{view}/chunk/{position}`, or
  `{base}/{shortcode}/{view}?w={window id}` for a window, then `build`, `hit` and
  the page's search, and the hit's mark id `hit-{row}-{first}-{last}` as its
  fragment) of the unit of the entry's target with its hit requested;
  `None` when the hit lies in no unit — its `unit_label`, its
  `readings` (a reading's `@wit` as given, else its element's name) and its
  `snippet` as the results built it.

`search_page::landing_model(project_slug, project_search, landing, marks)`
is what a reading page opened from a result draws (`LandingModel`):
`back_to_results_href` (the landing's search validated and canonical: the
results page the reader came from), the marked occurrences (`MarkModel`:
`id` `hit-{row}-{first}-{last}`, the ranges, `approximate`), the requested
one first, and `requested` (the hit is among the marks). Without marks (a
stale build, a busy server) it still links back.

### Reader pages

`areas/access/datei/server/src/serve/search.rs` renders the page model in the presenter.

- **Edition header.** Every page of a project names the edition
  (its title, linking to `{base}/{shortcode}`), followed on a reading or search
  page by that page's heading as its one `h1`, then the
  header's links; a search link, when the header has one, goes to
  `{base}/{shortcode}/search` and is `aria-current="page"` on the search pages
  (see "Edition header" in [`viewer.md`](viewer.md)).
- **`GET {base}/{shortcode}/search`** reads the raw query (`SearchRequest::parse`),
  runs `SearchService::run` with the arrival time taken at the handler's
  entry and renders `page_model`: the heading in the edition header (a
  view-scoped search's label, else "Search", also the page's title), the
  notices, the form, the filters and the results (`areas/access/datei/web/src/presenter/search/results.rs`). A
  project that is not published or has no search is a 404. NoQuery,
  Blocked, TooBroad and Found answer 200; `Busy` answers 503 with
  `Retry-After: RETRY_AFTER_SECS`, `Internal` 500, both
  `Cache-Control: no-store` and both the search page with the form and their
  message, without filters.
- **The form** sends `q`, `form`, `case` and `fuzzy`, and carries only the
  request's `scope`, View selection and filters as hidden inputs, so a new search
  starts at the overview. Typo tolerance keeps the reader's value without
  JavaScript: the checkbox (`fuzzy=1`, unchecked by default) is followed by a
  hidden `fuzzy=0`, and the URL reader keeps the first. The switch
  (`.fuzzy-option`) is shown only while Normalized and Insensitive are
  selected: `chrome.css` hides it with `:has()` on the checked radios, so it
  follows them at once, with or without a query, and a hidden switch still
  sends its kept value. Each enabled switch input has the id `search-switch-{name}-{value}`
  and a Datastar `data-on:change`: when `q` holds at least 2 characters it
  enables the form's disabled hidden `focus` input, sets it to the switch's id
  and submits the form, which navigates natively; the page the request leads to
  autofocuses the switch its `focus` names. A plain submit sends no `focus`.
- **Filters.** Each filter is a `div#filter-{id}` headed by its name in an
  `h3`. A single filter is shown open. With several, each heading holds a
  link (`a#filter-{id}-summary`, `aria-expanded`) to the same search with
  that filter's state flipped, landing on `#filter-{id}`; a filter is open
  or closed as the request's `open` and `closed` say, else open with at
  most 8 options, a selection, or the focus, and only an open filter
  renders its options. A closed filter holding selections shows their
  number beside its name. In the popover, filters are disclosures
  (`details#filter-{id}`, summary `filter-{id}-summary`); options are links carrying the id
  `search-opt-{filter id}-{value}` (each part percent-encoded, `-`
  included, so the `-` joining them is unambiguous), a
  value neither available nor selected is plain text; a
  filter with more than 8 options all of at most 12 characters lays them
  out as a grid. The server keeps the reader's place: on the page, an
  option's link adds `focus=<its id>` (the reserved parameter
  `viewer::focus::FOCUS_PARAM`, read by `viewer::focus::Focus`, which only
  compares the value with the rendered ids), and the page that follows
  renders the option with that id `autofocus`, its filter open. A filter's
  Clear link adds `focus=filter-{id}-summary`, and that heading element is
  `autofocus` on the page that follows. When `focus` names an option of a
  filter that is not rendered as a link (it became unavailable), that
  filter's heading element is `autofocus` instead and the filter is open. Only the
  link that sets the focus carries it; the popover's links carry none.
- **Results.** Views are disclosures, with their count when they have one
  listing; with several, each listing is headed with its own. Groups are
  disclosures; with more than one page of groups, their paging
  ("Groups {N}–{M} of {K}") is above them, and a listing shown on its own
  leads back to the overview. An entry is one link, or a plain block
  labelled "Not on any reading page" when it has no reading page; its
  snippet's marks are `<mark>`s cut by Unicode scalar offsets, followed by
  chips for an approximate mark and each reading. "Show all" opens a listing
  or group on its own with "← All results" and its paging. A page asked for
  past the last says so and shows the last.
- **Reading page.** A view with a view-scoped search shows its form in
  the edition header, after the header's links, on every unit and
  landing: its label (visually hidden, labelling the input
  `#scoped-search-q`), `q`, hidden `form=norm` (the view-scoped search is
  always normalized, case-insensitive and without typo tolerance, `fuzzy`'s default; the reader
  does not choose)
  and a hidden `scope`, plus the scoped view's reading state
  (`hide`, `hide-slot`, `pane`, `panel`, `toc-open`, the non-default `datei-{name}` toggles) as
  hidden inputs, a plain GET to `{base}/{shortcode}/search`. Enter submits. Right of the input, a "?" button
  (`aria-label` "Search help", `popovertarget`) opens a native `popover` (`#scoped-search-help`, headed
  "Search this view") after the form; it names the view it searches (the reading page's heading)
  and has the project search help's "Writing a search" (with what one result is:
  `search.scoped_result_name`, else a general description, and "Other passages" when the view lists
  configured result sets), "Normalization", "Case and typo tolerance" (case-insensitive, none,
  and a link to the project search for its further options), "Filters" when it offers filters,
  "Not searchable" and "Limits" (see "Search help" below), each example as typed
  (`code.example`) with the passage it finds (`q.found`, hits as `<mark>`).
- **`GET {base}/{shortcode}/search/popover`** runs the same search and answers
  a fragment in the results page's order — the notices, the filters, the
  results or the state's message. A failure answers the
  fragment with its message, status 200 and the results page's no-store
  and `Retry-After` headers (the results page keeps its failure statuses).
- **The popover.** A reading page with a view-scoped search places a
  native `popover` (`#scoped-search-results`) after its form, in the edition
  header. The form's `method` and `action` name the results page; with
  Datastar (`{base}/_static/datastar.js`) its `data-on:submit`, for a
  non-blank `q`, shows the popover and runs a `@get` of
  `{base}/{shortcode}/search/popover` with the form's content type and no
  retry (`shared_datastar::get(…).form().retry_never()`), which sends the
  form's fields. The route
  answers `datastar-selector: #scoped-search-results > .popover-results`
  and `datastar-mode: replace`: the popover holds an empty
  `div.popover-results` placeholder, and each answer's root replaces the
  previous one without morphing, so it mounts anew and its `data-init`
  focuses the popover on every fill. `data-indicator:_busy` on the form
  binds the popover's `aria-busy` while the request is pending. Datastar
  cancels a pending request per URL: a newer request to the same URL
  cancels it, but a filter link's request (its own URL) does not cancel a
  pending submit. Each filter link in the fragment has a
  `data-on:click__prevent` running
  `@get('{popover route with the link's query}', {retryMaxCount: 0})` and a
  `data-indicator:_busy`; the links carry no `focus`. Failures are
  answered 200 with their message, which Datastar patches; a network
  error patches nothing, so the popover keeps its earlier content. Escape or an
  outside click closes the popover (`data-on:toggle`), and focus returns to
  the input when it was on the body. The action strings come from the
  `datastar` module, each URL a JSON-encoded JavaScript string literal.
- **Shared pieces.** The finder panel ([`finder.md`](finder.md)) renders
  with the search page's notice texts (`notice_texts`), filter option
  (`filter_option`) and its compact limits (`COMPACT_OPTIONS`,
  `COMPACT_LABEL_CHARS`), results paging and resolved-page notice,
  and `thousands`; they are `pub(in crate::serve)`.
- **Search help.** A popover of the search page (`search/help.rs`), opened by the "?" button right of the form's Search button (`aria-label` "Search help"); it has no route of its own. Its sections are "Writing a search", "Options" (Normalized, Diplomatic, Case, Typo tolerance), "Filters", "Not searchable" and "Limits". What it says about the project's search profile comes from `ProjectSearch::help_facts` (`HelpFacts`): the substitutions, listed in order as `{from} → {to}` under Normalized; the query syntax characters (`*`, `"`, `\`) the profile indexes, which alone get the escaping example (and an indexed `*` drops the line on a `*` inside a word); and whether `note` is omitted by every, some or no rule, which "Not searchable" states for the edition. The view-scoped search's help (`scoped_help_popover`) shares its "Writing a search", normalization, "Filters" (when the scope offers filters), "Not searchable" and "Limits" parts; the limits come from `MAX_QUERY_WORDS`, `MAX_QUERY_CHARS`, `MAX_TERMS` and `BUDGET`.
- **Landing.** A unit URL carrying a search (`Landing::parse`, a non-empty
  `q`) — a chunk's or a window's (`?w=`) — resolves its unit, asks
  `SearchService::landing` for that view and position and renders it with
  `search_page::mark_map` (see `viewer.md`).
  Any failure on the search side shows the unit unmarked. The page has a
  "← Back to results" bar (`back_to_results` of the project's labels)
  beside the unit navigation, whose previous and
  next lead to the plain units (a window's by its `?w=` id); the requested
  mark is focused as "The hit is a selector" says. A mark sets its own colours (`background:#ffd84d`,
  `color:#000`); the `:target` mark has an outline, which fades after 2s
  unless the mark has keyboard focus.

## Tests

The tokenization cases are pinned in
[`areas/access/datei/store-build/tests/search_tokenization_cases.rs`](../../../areas/access/datei/store-build/tests/search_tokenization_cases.rs);
`clear` and the fingerprint in
[`areas/access/datei/store-build/tests/search_index_schema.rs`](../../../areas/access/datei/store-build/tests/search_index_schema.rs); the
status, its causes and what drops the index in
[`areas/access/datei/store-build/tests/search_index_status.rs`](../../../areas/access/datei/store-build/tests/search_index_status.rs); the
build, including that FTS terms are the engine's tokens, in
[`areas/access/datei/store-build/tests/search_index_build.rs`](../../../areas/access/datei/store-build/tests/search_index_build.rs), and
over a `file_driven` view in
[`areas/access/datei/store-build/tests/search_index_driven.rs`](../../../areas/access/datei/store-build/tests/search_index_driven.rs); the expansion in
[`areas/access/datei/store-build/tests/search_query_expand.rs`](../../../areas/access/datei/store-build/tests/search_query_expand.rs) and
the matching, including a suffix matcher plugged in beside `expand_word`, in
[`areas/access/datei/store-build/tests/search_query_match.rs`](../../../areas/access/datei/store-build/tests/search_query_match.rs); the
results in [`areas/access/datei/store-build/tests/search_query_units.rs`](../../../areas/access/datei/store-build/tests/search_query_units.rs)
and, for configured sets with the worked examples (Bibles, Keller,
Parzival), in [`areas/access/datei/store-build/tests/search_query_sets.rs`](../../../areas/access/datei/store-build/tests/search_query_sets.rs),
and over a `file_driven` view's windows, with the landing's marks on
them, in
[`areas/access/datei/store-build/tests/search_query_driven.rs`](../../../areas/access/datei/store-build/tests/search_query_driven.rs);
the listings and groups in
[`areas/access/datei/store-build/tests/search_listings_groups.rs`](../../../areas/access/datei/store-build/tests/search_listings_groups.rs);
the snippets in
[`areas/access/datei/store-build/tests/search_query_snippets.rs`](../../../areas/access/datei/store-build/tests/search_query_snippets.rs); the
dimension values, on Bibles- and Parzival-shaped fixtures, in
[`areas/access/datei/store-build/tests/search_dimension_values.rs`](../../../areas/access/datei/store-build/tests/search_dimension_values.rs)
(the region operations are tested in `areas/access/datei/store/src/ir/search_query/dimensions.rs`); the
dimensions, groupings and scoped filters in
[`areas/access/datei/store-build/tests/search_dimensions_config.rs`](../../../areas/access/datei/store-build/tests/search_dimensions_config.rs);
the landing marks in
[`areas/access/datei/store-build/tests/search_landing.rs`](../../../areas/access/datei/store-build/tests/search_landing.rs).
[`areas/access/datei/core/tests/search_index_sole_writer.rs`](../../../areas/access/datei/core/tests/search_index_sole_writer.rs)
keeps every write to a `search_*` table inside `ir/search_index/`. The
URL contract is tested in `areas/access/datei/web/src/presenter/search_url.rs`; the presenter's service, its
validation, the options of the filters, the view-scoped search and the
page model in
[`areas/access/datei/server/tests/search_service.rs`](../../../areas/access/datei/server/tests/search_service.rs); the reader pages
(the view-scoped search's page and reading-page form included) and the
landing in
[`areas/access/datei/server/tests/presenter_search_page.rs`](../../../areas/access/datei/server/tests/presenter_search_page.rs), a
window's link and its landing with the hit marked in
[`areas/access/datei/server/tests/presenter_search_driven.rs`](../../../areas/access/datei/server/tests/presenter_search_driven.rs),
and the marks in the reading render in
[`areas/access/datei/server/tests/landing_marks_render.rs`](../../../areas/access/datei/server/tests/landing_marks_render.rs) and,
in a file-driven slot, in
[`areas/access/datei/server/tests/landing_marks_driven.rs`](../../../areas/access/datei/server/tests/landing_marks_driven.rs).
