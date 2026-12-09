# Index pages

An **index page** lists the entities of a register (see
[`registers.md`](registers.md)) ordered by label under a declared
collation, without a query: each entity links to its unit in the
register's view and shows the places that point at it. An **entity
page** lists all of one entity's occurrences. Index pages are presenter
pages, not views.

## The declaration

The project declares its index pages in its configuration document:

```toml
[[project.indexes]]
id = "personen"
name = "Personen"
slug = "personen"
register = "data/Verzeichnisse/Personen.xml"
entity = { element = "person" }
label = { parts = [{ child = "persName/surname" }, { child = "persName/forename" }], separator = ", " }
collation = "de"
page_size = 25
initials = true
```

| Field | Meaning |
|---|---|
| `id` | `[a-z0-9-]+`, unique in the project; names the index in a view's `occurrences.index` |
| `name` | shown to readers: the header link (unless the header list labels it), the page heading and title; not blank, unique |
| `slug` | the URL segment, a view slug, unique |
| `register` | the `file` of a declared register |
| `entity` | which elements of the register file are entities: `element`, optional `attr` (`{name, equals}`), optional `ancestor` — the condition a result set uses |
| `label` | `parts`, each `{attribute = name}` or `{child = "a/b"}` (each step the first child of that name), and `separator` (default empty) |
| `collation` | a BCP 47 locale (`de`, `sv`, `und`) |
| `page_size` | entities per page, at least 1 |
| `initials` | whether the page offers the initial-letter filter |

Stored as JSON under `project_meta.indexes_json`; model and validation in
`ir::indexes` (`datei-store`). Applying the configuration
refuses a malformed or repeated id,
name or slug, a register the document does not declare, a label without
parts or with a malformed name, a collation that is no locale, and a page
size of 0, and the project's build fails. A well-formed locale without a collation of its own gets the
root order.

## Entities and labels

An index's entities are the elements of the register file that satisfy
`entity` and carry an `xml:id` held once in the file: an id held twice,
by any element, identifies no entity, as for pointer resolution. An
entity's label is the text of each part — an attribute's value, or the
child element's text read as a result set reads a child label
(`search_query::element_label_text`, at most 200 characters) —
whitespace-collapsed, the empty parts left out, joined by `separator`.
An entity whose every part is empty has no label.

## Order and initial groups

`ir::indexes::load` reads an index once and orders its entities with an
`icu_collator` collator for `collation`: labelled entities by label, ties
in document order, then the unlabelled ones in document order.

The initial groups come from the same collation, never from a letter
table: walking the ordered labels, a new group starts whenever a label's
first character differs, at primary strength, from the current group's
first character. Under `de`, `Ä` equals `A` and joins its group; under
`sv`, `Ä` is a letter of its own after `Z`. A group shows the least of
its first characters under the collation, uppercased (`A` for `Äbli`,
`Adam`, `adler`). Labels whose first character is no letter form one
group, shown `#`, first. An unlabelled entity is in no group.

## Name matching

A label is tokenized and folded with the project's search profile, as
the search folds a query (`ir::search_strings::TextFolder`: token characters,
case folded, marks stripped, substitutions applied). A typed name is
folded the same way; an entity matches when each of its tokens starts
one of the label's tokens.

## Occurrences

`ir::registers::occurrences_of` lists, for several entities at once, the
source elements of every resolved pointer whose target is the entity or
a local copy of it. `ir::indexes::place` places them in the units of the
given views: per entity by view (in the order given), then unit
position, then document order — one entry per occurrence and view
holding it, carrying the unit's label and the occurrence's durable id. An
occurrence in no unit of a given view is left out; a `file_driven` view's
units are windows, which no node addresses.

## The presenter

A project's indexes are loaded once, when its read model is built and
the project is loaded for serving (`serve::index::ProjectIndexes` in
`datei-server`): the ordered entities, their
groups and folded tokens, the registers, the published views in the
presenter's order (the configuration document's view order) with
their units' labels (`ir::indexes::place_views`), and, per view naming
an index in `occurrences.index`, its units' roots. An
index whose register file the project does not hold is left out.

| Route | Page |
|---|---|
| `GET {base}/{shortcode}/index/{slug}` | the index page; `initial`, `q`, `page` |
| `GET {base}/{shortcode}/index/{slug}/{id}` | one entity, by `xml:id`; `page` |

`index` is a reserved view name, like `search`, `theme.css` and
`logo.svg`. An unknown slug or id is a 404.

- **Index page.** The heading, in the edition header, is the index's name. A name form (`q`,
  labelled "Name"), the initials (when `initials`; a link per group, the
  current one `aria-current`), then the page's entities. The name form
  does not carry `initial` and an initial link carries no `q`, so each
  starts over; a URL with both (paging keeps both) narrows by both. An
  unknown `initial` is ignored; a repeated parameter keeps its first
  value. Each entity: its label (else its `xml:id`)
  linking to its unit in the register's view
  (`{base}/{shortcode}/{view}?at={durable id}#{durable id}`), plain text when that
  view is not published or no unit holds the entity; then its first 5
  occurrences, each a link landing on it with its unit's label, and with
  more, "All occurrences" to its entity page. An entity without
  occurrences shows its label only. Paging as the search pages; a page
  past the last shows the last with its notice.
- **Entity page.** Titled "{label} – {index name}", headed in the edition
  header by the label linking to the entity's unit; its occurrences 50 per page.
- **Budget.** The occurrences of a page are read under a search slot
  within the search's 2 s budget (`SearchService::blocking`), the
  deadline checked between the reads; past it, or without a slot, the
  page answers 503 with `Retry-After`, never cached. Narrowing and paging
  are in memory.
- **Header.** Every page of the edition links each index by its name
  after "Search", `aria-current` on its index and entity pages.

## Occurrences beside a register unit

A view with `container` chunking names an index in `occurrences.index`
(view config). On a unit whose container root is an entity of that
index, the reading page shows, after the text, the entity's first 5
occurrences and, with more, "All occurrences". The one entity's
occurrences are read on the page's own connection, outside the search
slots. Applying the configuration refuses an id that names
no index and a view that does not chunk by container.

## Tests

The declaration, entities, labels, order, groups, matching and placement
in [`areas/access/datei/store-build/tests/indexes.rs`](../../../areas/access/datei/store-build/tests/indexes.rs); the pages, the header and
the occurrences beside a unit in
[`areas/access/datei/server/tests/presenter_index_page.rs`](../../../areas/access/datei/server/tests/presenter_index_page.rs).
