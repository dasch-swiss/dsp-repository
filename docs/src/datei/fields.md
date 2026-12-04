# Fields and the finder keys

A view whose units are chunks can declare structured **fields** and a
**finder**. They are `view_config` rows, written by applying the
configuration document. The Rebuild's fifth step reads the values of the
fields from the read model into derived tables ([Values](#values),
[The build](#the-build)); the finder label, page size and the fields'
names and flags are read at use. The presenter's finder panel reads them
([`finder.md`](finder.md)).

```toml
[[views.config]]   # view "briefe"
"finder.label" = "Briefe finden"
"finder.page_size" = "25"
"finder.fields" = '''[
  {"id": "date", "name": "Datum", "type": "date",
   "element": "date", "ancestor": "correspAction",
   "ancestor_attr": {"name": "type", "equals": "sent"},
   "value": {"attribute": "when"},
   "filterable": true, "sortable": true, "shown": true},
  {"id": "correspondent", "name": "Korrespondenz", "type": "text",
   "element": "persName", "ancestor": "correspAction",
   "value": "text", "collation": "de",
   "filterable": true, "sortable": true, "shown": true}
]'''
```

## The keys

| Key | Value | Absent |
|---|---|---|
| `finder.label` | a string; switches the finder on | no finder |
| `finder.page_size` | an integer, at least 1: how many units the finder lists at once | required when `finder.label` is set |
| `finder.unavailable` | `disable` or `hide`: whether the options of a text filter that cannot combine with the current query are hidden instead of shown as not available; needs `finder.label` | `disable` |
| `finder.layout` | `columns` or `stacked`: whether the finder's filters and results sit side by side on a wide viewport ([`finder.md`](finder.md)); needs `finder.label` | `columns` |
| `finder.free_text` | a string: switches on the finder's free-text filter and is its label; needs `finder.label` | no free-text filter |
| `finder.view_order_label` | a string: the name of the view's own order in the sort select; needs `finder.label` | "View order" |
| `finder.count_label` | a string: what the result count counts, rendered after the number ("4,471 Briefe"); needs `finder.label` | the count alone |
| `finder.fields` | a JSON list of field definitions | no fields |

A whitespace-only `finder.label` reads as no finder, as
`view.unit_select_label` does. Fields and a label are independent: fields
without a label and a label without fields are both valid.

`view_config::resolve_finder` returns the label, page size and
`finder.unavailable`, `finder.layout`, `finder.free_text`, `finder.view_order_label` and `finder.count_label` (`None` without a non-blank label; an error for a
label without a page size) and `view_config::resolve_finder_fields`
returns the definitions (empty when absent). Both rows are read at use,
not part of the search index fingerprint.

## A field definition

A field is an entity condition (where a value is found), a value source, a
type and three flags. Model and checks in `ir::fields`.

| Member | Meaning |
|---|---|
| `id` | `[a-z0-9-]+`, unique in the view; the same id in two views of a project has the same type |
| `name` | shown to readers; not blank, unique in the view |
| `type` | `text`, `date` or `number` |
| `element`, `attr`, `ancestor` | the entity condition, spelled as for result sets, dimensions and index pages |
| `ancestor_attr` | `{name, equals?}`: an attribute predicate on the `ancestor` element; only with `ancestor` |
| `value` | `{"attribute": name}` (an attribute of the matched element), `"text"` (its text), or, for a date field only, `{"attributes": [name, …]}` (several attributes, see "Dates") |
| `regex` | optional; applied to the value: capture group 1, else the whole match; a non-match leaves the value out |
| `collation` | a BCP 47 locale; required for a text field that is `filterable` or `sortable`, refused on any other field |
| `filterable`, `sortable`, `shown` | booleans, all required |

`ancestor_attr` is a member of `ir::search_result_sets::EntityCondition`
and is accepted only by field definitions. The wires of result sets,
dimensions and index pages are `deny_unknown_fields` and refuse it. A
field's condition has no `label`.

A date field's `value` must be one or more attributes; `attributes` is
refused on any other field, when empty, with `xml:id` or with a name listed
twice. An unknown member is refused.
A stored member `searchable` is read and has no effect;
`view_config::searchable_flags` names each view and field that carries it.

## Checks and where they run

Every refusal is an `IrError::InvalidConfig` naming the view and, where it
can be identified, the field (`view "briefe": finder.fields: field "date"
(entry 0): …`).

| Check | Runs in |
|---|---|
| malformed JSON; an unknown member; an unknown type; an id outside `[a-z0-9-]+`; a blank name; an id or name used twice in the view; an invalid regex; `ancestor_attr` without `ancestor`; a collation missing, misplaced or not a locale; a date field reading text | `config_doc::validate_definitions` (`fields::parse_fields_syntax`) |
| a `finder.page_size` that is not an integer of at least 1, with or without a label | `apply_view` through `resolve_finder` |
| a `finder.unavailable` other than `disable` or `hide`, with or without a label | `apply_view` through `resolve_finder` |
| a `finder.layout` other than `columns` or `stacked`, with or without a label | `apply_view` through `resolve_finder` |
| a key that needs `finder.label` (`finder.unavailable`, `finder.layout`, `finder.free_text`, `finder.view_order_label`, `finder.count_label`) without one | `apply_view` |
| one field id with two types across the views of the document (the error names the id and both views, in either view order) | `config_doc::validate_definitions` |
| `finder.label` without `finder.page_size` | `apply_view` through `resolve_finder` |
| `finder.label` or non-empty `finder.fields` on a view whose unit model is not `Chunks` (a whole view or a file-driven view) | `apply_view` |

A view that sets `finder.free_text` while the search cannot answer it (the
view is excluded from search, or the index is missing or out of date) is
named by
`search_index::free_text_problems`.

`validate_definitions` is pure and runs before anything is written; the
page size, the label without a page size and the unit model are checked
by `apply_view`, which runs inside the Rebuild's transaction, after the
view's rows are written. A refusal fails the project's build.

## Values

`ir::fields_index` reads, for every view with at least one field, the
values each unit holds. Everything it reads is in the read model; the TEI
files are not opened.

**Which elements a unit holds.** A field matches the elements named by its
`element` (and `attr`) that are *present* in the unit: a leaf lies in the
element's subtree within the unit's range, so an element spanning several
units belongs to each of them. An element inside a `teiHeader` belongs only
to a unit that is a whole `TEI` (its root is a `TEI` and its range covers
the root's subtree) or whose root lies inside that header; any other unit
holds no header element. With
`ancestor`, the element must lie strictly inside an element of that name
(carrying `ancestor_attr`, if given); the element is not its own ancestor,
and the ancestor may lie outside the unit.

**What an element reads as.**

- `{"attribute": name}` reads the attribute; `xml:id` reads the element's
  `xml:id` as written in the source.
- `"text"` reads the element's text under the view's whitespace rules
  (`whitespace.rules`, the text a unit label reads).
- Whitespace runs collapse to one space, none at either end.
- `regex` then applies to the collapsed value: capture group 1, else the
  whole match, collapsed again; a non-match leaves the value out.
- An empty value is left out.

**Distinct values.** A unit holds each distinct value of a field once: a
text field by its text, a date or number field by its range. `seq` counts
the values from 0 in the document order of each value's first occurrence.

**Dates.** A date field reads the attribute its `value` names, after
`regex`, and holds a range of day numbers (days since 1970-01-01,
proleptic Gregorian).

- A literal is `[-]YYYY`, `[-]YYYY-MM` or `[-]YYYY-MM-DD` (a year has four
  to nine digits), or an `xs:dateTime` whose time part starts `HH:MM`,
  read as its date; a trailing `Z` or `±HH:MM` is dropped. A year alone is
  its first to its last day, a month likewise.
- Years are astronomical: `0000` is 1 BCE and follows `-0001`. A day the
  month lacks (`2023-02-30`) does not parse.
- The range is the literal's, at its precision. `notBefore` and `from`
  hold only its first day and leave the end open; `notAfter` and `to` hold
  only its last day and leave the start open (an open side is a `NULL`
  `num_lo` or `num_hi`).
- With `{"attributes": [...]}` each listed attribute present on the element
  gives its range as above, in the listed order: the first that gives a
  start is the start, the first that gives an end is the end, so
  `["when", "notBefore", "notAfter"]` reads `@when`, and without it the pair
  (`notBefore="1850" notAfter="1859"` is 1850-01-01 to 1859-12-31). A present
  value that does not parse leaves the element out, as below.
- `value` holds the attribute as written; with `attributes`, the values used,
  joined by " – ".

**Numbers.** The value, after `regex`, is a finite decimal number in the
form Rust's `f64` parses; `num_lo` and `num_hi` both hold it.

**What is left out.** A date or number that does not parse gives
no row; the build reports it (below). A text value cannot fail.

## The tables

Derived state, written only by `ir::fields_index`
(`areas/access/datei/store-build/src/ir/fields_index/`), without foreign
keys.

| Table | What it holds |
|---|---|
| `field_values` | One row per (view, unit root node, field, `seq`): `value` as read, and `num_lo`, `num_hi`: the number (both equal) or the first and last day of a date; `NULL` is an open bound, and both are `NULL` for a text value. |
| `field_meta` | One row: the fingerprint and the build time. |
| `field_inputs` | The fingerprint's parts: one row per part name and its digest. |

`fields_index::clear` empties the three. `db::clear_built_indexes` calls
it beside `search_index::clear`, and every writer of loaded rows calls that
(the file load and `config_doc::apply_config`), so a read model's values
are never older than its loaded rows. The Rebuild builds them in its fifth
step, after the loaded rows are final.

## The build

`fields_index::build` replaces the values in one `BEGIN IMMEDIATE`
transaction; a failure rolls it back and keeps the previous values.

1. The fingerprint is taken inside the transaction. A bound TEI file
   without a `content_hash` is `IrError::FieldsSourceNotLoaded`, naming
   it; nothing is written.
2. The three tables are emptied.
3. Each view with fields, by id, is read: its units are the view's
   `route_map` in display order, and the build reports the view's name as it
   starts. A view with no units has no values.
4. The `field_meta` row and a `field_inputs` row per part are written.

When another connection holds the project's write lock, `BEGIN IMMEDIATE`
waits for the connection's `busy_timeout` and the build is
`IrError::FieldsBusy`.

The build returns a `BuildReport`: the views built, the rows written and the
values left out as `Problem`s, each with its view, the unit's position and
label, the field and the value as read. The first 50 are listed, ordered by
view, unit position, field and value; the rest are counted. A value is
reported once per unit and field.

## Fingerprint

`fields_index::fingerprint` takes a SHA-256 per named **part** in the
canonical encoding the search index uses (`ir::fingerprint_encoder`), and
an **overall** one over the parts in order: their count, then each name and
digest. The parts, in this order:

| Part | Input group |
|---|---|
| `engine` | `fields_index::ENGINE_VERSION`: bumped when the reading of dates, numbers or text, the collapsing of whitespace or the membership of elements in units changes. |
| `fields:<id>` | Per view with fields, by id: each field's id, type, condition, value source and regex, by field id, and the view's whitespace rules. A field's name, flags and collation are not read by the build and are not in it. |
| `units:<id>` | The view's unit model, its `route_map` rows and its bound TEI files. |
| `labels:<id>` | The view's unit labels (`chunk_labels`). |
| `orders:<id>` | The view's unit order (`chunk_orders`). |
| `file:<id>` | Per TEI file bound to a view with fields, by id: its `content_hash`. |

The build and the fingerprint list views through one function, so they
agree on which views the tables hold. Part names are typed once, by
`fields_index::Part` (`name` and `parse`).

## Status

The Rebuild builds a read model from empty, so in this repository the
values are always current. `fields_index::status` (in `datei-store`)
compares the values with the current inputs, on
demand, inside one savepoint:

1. **missing**: no `field_meta` row, whatever the inputs;
2. **current**: the fingerprint of the current inputs equals the stored
   one;
3. **out of date**: otherwise, with a cause per part that differs from the
   stored part or that only one side has. A bound file without a
   `content_hash` makes the values out of date.

| Part | Cause |
|---|---|
| `engine` | field engine changed |
| `fields:<id>` | fields of view '`<name>`' changed |
| `units:<id>` | units of view '`<name>`' changed |
| `labels:<id>` | unit labels of view '`<name>`' changed |
| `orders:<id>` | unit order of view '`<name>`' changed |
| `file:<id>` | files changed: up to 5 `original_path`s by id (the id when the file is gone), then "and N more"; one cause for all files |
| none | files not loaded: the bound files without a `content_hash`, named the same way |
| none | the recorded inputs of the fields are incomplete: the overall fingerprint differs and no recorded part does, so the list is never empty |

A view is named by its current name; a removed one is `view #<id>
(removed)`.

`fields_index::ensure_publishable` turns out-of-date values into
`IrError::FieldsOutOfDate`, whose message names every cause; missing or
current values pass. Nothing in this repository calls the status or the
check; the Configurator (dsp-incubator) does, on a database it edits in
place.
