# The finder

A **finder** lists a view's units and narrows them by selected
values and ranges of the view's fields and by free-text chips, ordered by
a field. It is a
**panel** beside the text of the view's reading pages, with no route of
its own. The view's finder label is its heading; its fields and page size
are declared as described in [`fields.md`](fields.md).

## What loads with the project

`serve::finder::load` (`datei-server`) reads, once, when the project's read
model is built and the project is loaded for serving, for each published
view (`view.published`) with a finder label: its units in display order (position `n`, as `/chunk/{n}` names
it, and label), the stored field values of each unit, and the field
definitions. A request is set operations over this model; only its free-text
chips reach the database, which the reader search answers per request
(see "The chips' search").

- A view whose fields were never built (no `field_meta` row) keeps its
  unit labels only: the panel offers the list.
- A project with no such view has no finders; a view without a finder
  label has no finder panel.
- New field values reach the finder at the next start, which builds the
  read model again.

## The URL

The finder's state rides in the query of the reading page, beside its
other parameters. Every name opens with `find.`: `q` is the search
landing's term on the same page, so the finder's names must not share it.
Only names opening with `find.` are read; the panel is a pure function of
the address.

| Parameter | Meaning |
|---|---|
| `find.f.<id>` | a selected value of the text field `<id>`; repeated for several |
| `find.from.<id>`, `find.to.<id>` | the bounds of a date or number field |
| `find.sort`, `find.dir` | the sorting field (sortable) and `asc` (default) or `desc` |
| `find.page` | the page of units, from 1 |
| `find.q.<id>` | narrows the value list of the text field `<id>` |
| `find.p.<id>` | the page of that value list |
| `find.filters` | `hide` hides the filters region; written only when set, after the order and the page and before the chips and the selections; any other value is ignored with a notice |
| `find.text` | a free-text chip, normalised, in the order added; repeated for several; read only with `finder.free_text` |
| `find.add` | a chip to add, from the free-text input; it starts the lists on their first page and is never written in a link |

An empty value is an absent parameter; a single-valued parameter keeps
its first occurrence. A first page of a value list is not written. Dates
are read by `request::query_date`: the field's date forms
(`fields_index::parse_date`), `D.M.YYYY` and `M.YYYY` (day and month of one
or two digits), and a four-character year whose last one to three digits are
`X` or `x` (`185X` is 1850–1859); a `from` is the date's earliest day, a `to`
its latest; a number is a finite
decimal. A range whose `from` lies above its `to` is swapped.

Notices (the search page's wording) report a parameter the panel ignores:
an invalid `find.dir`, `find.sort`, `find.page`, `find.p`, `find.from` or
`find.to`; a `find.f.`, `find.from.`, `find.to.`, `find.q.` or `find.p.`
of a field the view does not offer as filterable, or of the other type; a
selected value the field does not hold; a query string cut at the pair
cap. They show in a `role="status"` `div.notices`, in the filters region or, when there is none or the filters are hidden, right after the results header. With `finder.free_text`, a chip is refused
when it holds no word character, is too short, is too long, duplicates a
chip or would make more than 10 words in all. The chips' search reports
that some chips found nothing, that the search is busy or not available,
or that it could not be carried out.

`FinderRequest::to_query` writes the canonical query: ranges
(by field id), order, page, narrowing and value pages, the chips
(`find.text`), then the selections (field id, then value, by code point). Selections come last so
that the rest survives the pair cap. Only what differs from its default
is written. Every link of the panel is the canonical form of the request
with one part changed.

## Where it renders

`details.finder-panel` in `.reading-body`, before the edition text, while
the finder is the panel shown ([`toc.md`](toc.md), The panel). On a
narrow screen the disclosure is closed, above the text, headed by its
`summary` (the finder label). On a wide screen, where the browser styles
`::details-content`, it is open with no summary, beside the text, and
scrolls on its own. The panel's `aside` holds the label as heading and two
regions. The filters region (`section.finder-filters`, labelled "Filters")
holds the form with its chips, the panel's notices and the filters; it shows
when the form or a filter does and the filters are not hidden. The results region
(`section.finder-results`, labelled "Results") always shows: it opens with a
sticky header (`header.results-head`) that stays at the top of the panel's
scroll while the cards pass under it; it holds the count (followed by
`finder.count_label` when set: "4,471 Briefe") and, when a chip found
nothing, its notice (`div.results-status`); then the page notice and the
paging follow; then come the units, or "Nothing found." when no unit is found. A finder with neither form nor filters shows
the results region alone, right after the heading, as does a finder whose
filters are hidden.

The view's `finder.layout` ([`fields.md`](fields.md)) is rendered as
`data-layout` on the `aside` and decides the width bands of a wide screen:

- 1240px and wider, `columns` (the default): the drawer is as wide as both
  columns, the filters region on the left and the results region on the
  right, each scrolling on its own, a vertical rule between them; the heading row (heading and toggle) spans both. The results
  header is sticky within the results region. At 1240px the two columns leave
  the edition at least 520px beside the drawer and its handle, and the results
  column holds its paging on one row.
- 801 to 1239px: one column, the panel scrolling as a whole.
- 800px and narrower: the closed disclosure above the text.

In one column a horizontal rule separates the filters from the results. `stacked` keeps one column in every band. A finder without a filters region
(the results alone) spans the drawer's width in `columns`, which then keeps
the drawer's normal finder width.

## What carries it

The finder state is part of the reading state (`ReadingState`,
`areas/access/datei/web/src/presenter/reading_state.rs`), written beside the carried query
(`hide`, `hide-slot`, `panel`, `toc-open`; `areas/access/datei/web/src/viewer/carried_query.rs`) by every
chrome link and form, so a click never drops the list as the reader left
it:

- Prev/Next and the unit filter (its hidden inputs);
- the TOC's links into the view being read;
- the panel and slot toggles (their hidden inputs);
- the panel's own links and form: the unit links, the value toggles,
  value paging, the "Clear" link, unit paging, the filters toggle;
- the panel's rail, handle and tabs.

`find.filters` is part of the finder state, so every one of these carries it.

A link inside the edition body (an entity link, a cross-reference)
carries the carried query alone, not the finder state.

The finder state is written by the server alone, beside the carried
query. The reserved `focus` parameter (see "Keeping the place")
is carried by the value toggles, the "Clear" links, the form's "+" button,
hidden default button and sort selects and the chips' and range chips' remove links alone: each sets it, none
copies it on.

## The panel

**The form** `#finder-panel-form` (GET), shown when `finder.free_text` is
set or a field is sortable, filterable or a range. It opens with a hidden
default button (`#finder-panel-apply`, `name="focus"`, that id as its value)
and a disabled hidden `focus` input. When a field is sortable, the order comes
first (`div.finder-sort`): a visible label "Sort by" for a sort field select
(`find.sort`: `finder.view_order_label` for the view's own order, default "View
order", then each sortable field) and an ascending/descending select
(`find.dir`). Each select submits the form when changed (Datastar
`data-on:change`, `shared_datastar::submit_naming_focus`: it enables the hidden
`focus` input with the select's id), so a changed order applies at once; without JavaScript,
Enter in a field still submits through the default button. With
`finder.free_text` follows a visible `label` (the setting's text) for the input
`#finder-panel-add` (`find.add`, `type="search"`, never pre-filled) and a "+"
button (`name="focus"`, value `finder-panel-add`, `aria-label` "Add {label}").
When the edition has a search, a "?" button follows (`aria-label` "Help on
{label}", `popovertarget` `finder-panel-text-help`), opening a popover in the
search help's frame with the chips, wildcards, normalization (linking the search
of the whole edition), limits and not-searchable sections. The chips follow
(below); the selected values, the applied ranges and the chips travel as hidden inputs. It submits to the toggles' action with the toggles' position inputs
(the unit's `w`, or `/chunk/{n}`) and the rest of the reading state as hidden
inputs; it carries neither `find.page` nor any `find.p.<id>`, so a submission
reopens the list on the page holding the displayed unit (the first page when it
is not in the result) and every value list on its first page. The filters'
narrowing (`find.q.<id>`) and range (`find.from.<id>`, `find.to.<id>`) inputs
of a field without an applied range belong to it by `form`; Enter in them submits through the default button.

**The chips**, with `finder.free_text`, are a list `ul.finder-chips` of the
request's chips in the order added, inside the form after the "+" button,
so the tab order is the sort selects, the input, "+" and the chips' remove
links. Each item holds the
chip's text, its mark when the chip was not answered (" — too broad",
" — not answered in time", as text) and a remove link "×" with
`aria-label` "Remove {chip}", with an id keyed by the chip's case-folded
text. The link leads to the state without that chip, on the first page,
with the focus on the next chip's remove link, or on `#finder-panel-add`
after the last chip. The focus ids are `finder-panel-add`,
`finder-panel-apply` (both autofocus the free-text input; without the setting the sort field select),
`finder-panel-sort` and `finder-panel-dir` (each autofocuses itself), the chips'
remove links (each autofocuses itself), `finder-panel-from-{field}`
(autofocuses a range filter's `from` input and opens its filter) and
`finder-panel-filters-toggle` (autofocuses itself), and the paging links of
the results (`finder-panel-page-prev`, `finder-panel-page-next`) and of a
filter's values (`finder-panel-filter-{id}-page-prev`, `…-next`): each names
as the focus of the page it leads to the same link there, or the other one
when that page lacks it (the first page has no "Previous", the last no
"Next"), and autofocuses it; a filter is open while the focus names one of
its paging links. The panel `details` is open when the focus names any of
them or any element of a filter. The notices, the refusal of a chip among them,
render in a `role="status"` region like the count.

**Filters**, one disclosure per filterable field
(`details#finder-panel-filter-{id}`). A text field with values lists them
as links that toggle the value: selected values first, then the others
narrowed by `find.q.<id>` (each word a prefix of a token of the value), in
collation order, paged by the page size with `find.p.<id>`; open when its
narrowing term `find.q.<id>` is set, a value is selected or it holds the
focused value, else closed; compact for more than 8 values
of at most 12 characters; a "Clear" link drops the field's selections; a
value page past the last resolves to the last with a notice. A date or
number field with at least one value in the view shows a `from` and a `to`
input, never pre-filled, open when a bound (`find.from.<id>` or
`find.to.<id>`) is set, else closed. With a bound set, the range is applied
and the filter holds, in place of the inputs, their span and help, one chip
in the free-text chips' markup (`ul.finder-chips`): "{name}: {from} – {to}",
"{name}: from {from}" or "{name}: up to {to}", each bound as typed, and a
remove link "×" (`#finder-panel-range-remove-{field}`, `aria-label`
"Remove {chip}"). The link leads to the state without both bounds, on the
first page, with the focus on the field's `from` input
(`finder-panel-from-{field}`); a field holds one range at a time. Below the
inputs, `p.range-span` gives the lowest and highest bound the
units hold (`Finder::span`; for a date its years, `fields_index::year_of_day`)
and "Press Enter to apply."; the inputs are described by it. A date field's
inputs carry a placeholder, an HTML `pattern` of the accepted forms
(`request::DATE_PATTERN`, without a time) with a `title` naming them, so the
browser explains a wrong form before submitting, and a "?" button
(`aria-label` "Help on {name}") opens a popover
(`#finder-panel-range-help-{field}`, the search help's frame) on the forms,
the bounds, `X`, how an entry's date is compared and the edition's span. A value toggle or "Clear" link drops `find.page`, so the
list reopens on the page holding the displayed unit (the first page when it
is not in the result).

**The filters toggle** `a.filters-toggle#finder-panel-filters-toggle` stands in
the heading's row (`div.finder-head`: the `h2`, then the toggle, right-aligned), right after the heading and before the filters region, whenever the finder has a filters region.
It leads to the same reading state with `find.filters` flipped, at the displayed
unit, naming its own id in `focus`. It reads "Hide filters" while the region is
shown. While `find.filters=hide` the region (form, chips, notices, filters) is
not rendered, the panel's notices follow the results header, the link reads "Show filters", followed by " (N)" (read "(N set)" by a screen reader)
when N is above 0: N is the chips, plus the selected values of every field,
plus the set range bounds (each `from` and `to` counts one). With the region
absent the drawer keeps its single finder width and the results span the
panel, also in the two-column layout of the wide band.

**The status** is the count of the found units, followed by `finder.count_label` when the view sets it, in the header's status region; **the list** is an ordered
list `ol.units` of the page's units, each a card: the link to the unit by its
label (`a.entity-label`) is its header, followed by the fields marked shown in
`div.unit-fields` (`span.unit-field`, each value its own `span.unit-value`).
The link's area covers the card, so a click anywhere on it opens the unit. The
link to the displayed unit has `aria-current="page"`; its card carries the current
background and a start bar (a start border in forced colours). **Paging** (`Page N of M` as plain text between
previous and next, which are bordered like buttons) stands in the results header when there is more than one page. A page past the last resolves to
the last with a notice.

The page size is `finder.page_size`, for the units and for each value
list.

### Orientation

With no `find.page` in the address the list opens on the page that holds
the displayed unit among the found units (the first page when it is not
among them). A `find.page` is explicit and is taken as written, so paging
through the list keeps the reader where they paged to while the unit
changes under it.

### Keeping the place

The panel scrolls on its own (`#finder-panel-root`); in the two-column layout the filters and the results each scroll on their own. Each value of a text
filter has the id `finder-panel-opt-{field}-{value}` (each part encoded
with `search_url::encode`, `-` included, so the `-` joining them is
unambiguous), and its toggle link names that id in the reserved `focus`
parameter. The filter's summary has the id
`finder-panel-filter-{field}-summary`, which its "Clear" link names. The form's hidden default button has the id
`finder-panel-apply`, `name="focus"` and that id as its value, so Enter in
a field (it uses the form's default button) names it too; the filters toggle
names its own id, and the panel `details` opens for it; a changed sort
select names its own id. The reading page that answers reads `focus` into
`ReadingState::focus` (`areas/access/datei/web/src/viewer/focus.rs`, `Focus`), which only
compares it with the ids it renders: the value or button the request names
is rendered `autofocus`, and the filter holding a named value is open. A
named value that is not rendered as a link (paged out, or not available)
makes its filter's summary `autofocus` instead. A reading page that lands
on a requested search hit keeps the hit's `autofocus` alone. The place is
therefore the address's, kept by the server.

## Narrowing

`Finder::find` returns the positions of the units a `Query` finds.

- **Values.** Within one text field the selected values combine with OR;
  across fields the fields combine with AND. Only filterable text fields
  with a collation hold a value list.
- **Ranges.** A date or number field's unit holds ranges (a number is
  `lo = hi`, a date its first and last day; an open side is infinite). A
  unit is found when one of its ranges overlaps the interval `[from, to]`
  (`lo <= to` and `hi >= from`); an absent bound is open. With a bound set,
  a unit without a value of the field is left out.

## The chips' search

A request with chips, on a reading page whose shown panel is the finder,
asks the reader search ([`search-index.md`](search-index.md)) once per
chip, within the search budget: the chip as one quoted phrase (a backslash
written `\\`), normalized, case-insensitive, exact, in the reader syntax (a leading or
trailing `*` inside the phrase is a wildcard), scoped to the view. A chip's
answer is the positions of the units holding it, "too broad" when the search
is too broad or any of its words matches more terms than the term cap keeps
(a chip with such a word would silently drop units), or "not answered in
time" when the budget passed first (it and every later chip). A chip the
parse blocks was refused before it was added. When the edition has no
search, the search is busy or fails, or the view is not one the search
covers, no chip is searched: no unit is found and the notice says why.

## Availability

The units the chips find (the union of the answered chips) join the ranges
and the selections: they narrow the list and the availability of the
values alike.

`Finder::availability` tells, for each value of a text field's list,
whether choosing it can combine with the request: the value's units meet
the units found by the ranges and by the selections in the **other**
fields. A field's own selection does not restrict its own values. A value
the request selects is always available. By default an unavailable value
is shown as plain text, not a link; with the view's `finder.unavailable`
set to `hide` it is left out, unless selected, before the narrowing term
and the paging count the values, so the pages hold only shown values. A
filter left with no value to show says "no values"; one that lists no value
because its narrowing term matches none of the values to show says "no
match". The two lines appear when no value is selected. The narrowing input
stays in both cases.

## Order

Without `sort` the units are in display order. A sortable field orders
the units ascending or descending by its first key:

- text: the value's rank under the field's collation (values equal under
  the collation tie); a unit's key is its first value;
- date: the unit's smallest range, by `lo` then `hi`;
- number: the smallest `lo`.

Units with equal keys keep display order in both directions; units
without a value come last in both directions.

## What it reuses

The panel reuses the search page's pieces
([`search-index.md`](search-index.md), Reader pages): the URL reader
(`search_url::Params`, `parse_page`, `clip`, `encode`), the notices and
their texts, the filter option rendering and its compact limits, the
paging and resolved-page notice, the thousands formatting. Page resolution
comes from the index pages ([`indexes.md`](indexes.md)). The reading page that holds the panel is
described in [`viewer.md`](viewer.md).
