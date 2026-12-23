---
title: "fix: CPE's browse filters stop offering crawlers an unbounded number of links"
type: fix
date: 2026-12-23
author: "Balduin Landolt"
status: draft
linear: DEV-8176
---

# CPE's browse filters stop offering crawlers an unbounded number of links

## Why

Every facet option on a CPE browse page is a link that adds or removes one filter. Facets are multi-select, so a crawler
that follows links finds a practically unbounded number of URLs over the same resources. DPE had the same trap, and it
took `repository.dasch.swiss` down on 2026-11-24 (DEV-8065). No project served today has a facet panel, so this is fixed
before the first one does.

From code reading, the same page has a second defect: a live search does not re-render the facet panel and a facet
toggle does not re-render the search row. Each builds its next request from the query it was rendered with, so toggling
a facet after a live search drops the search.

## What is different afterwards

On a page with a resource list:

- A facet option is a checkbox. Changing it narrows the list in place; there is no Apply button.
- Facets, search text, order and list/grid view hold together: changing one never drops another. Any change of facet,
  search or order starts at page 1.
- The address bar does not change while the visitor filters. **Copy link** gives the URL of the view on screen, and that
  URL renders the same view on a plain `GET`. Enter in the search field, and its arrow button, navigate to that URL.
- Filter chips, a group's "clear" and "Clear all" are plain links that navigate to the view without that filter.
- A disclosure the visitor opened in the panel stays open when the list is narrowed.
- An unfiltered page holds no link to a filtered one. A narrowed page (a declared facet key or `q` with a non-empty
  value, whether or not it matches anything) carries `<meta name="robots" content="noindex, nofollow">`, and its pager,
  view-toggle, chip and clear links carry `rel="nofollow"`.
- Keys and values with `&`, `=`, `+`, `#`, a space or non-ASCII characters work, in the form and in chip links (the
  facet part of DEV-8703).
- On a page whose route has a parameter, narrowing the list keeps the parameter (DEV-8702).

**Out of scope:** Copy link on a record page that also holds a list, whose breadcrumb is the record's and leaves the
list's filters out today (no project has such a page); the compound reader and record viewer, `robots.txt`, a loading state (DEV-8679), compression
(DEV-8658), DPE's own `replaceState` (DEV-8659), and the comments in code this change does not touch (#582).

## How to check it

| Case | Expected |
| -- | -- |
| Unfiltered faceted page, HTML | no `href` containing a facet key or `q=`; no robots meta |
| `?role=R_01`, `?role=no-such-value`, `?q=hat` | robots meta; `rel="nofollow"` on whichever of pager, view toggle, chips and clears are shown |
| `?sort=name`, `?page=2`, `?view=grid` | no robots meta |
| Type a search, wait, then tick a facet; and the reverse | both apply; chips show both |
| Tick two facets quickly | the result is that of both |
| Keep typing while an answer arrives | no typed character is lost |
| Tick and untick a facet by keyboard, also inside "Show N more" | focus stays on that checkbox, and no other box changes |
| Press Enter or the arrow while an answer is on its way | the page navigates to the URL of the view |
| Tick, then follow a record and go Back | boxes and list agree |
| Choose an order with facets and search active, then tick a facet at once | all survive; the panel closes; focus is on its summary |
| Facet value `a&b=c+d é` | ticking selects it; its chip link removes exactly it |
| Tick a facet, then switch language or appearance | the filters survive |
| Parameterised page with a scoped list | the fragment's rows equal the page's |
| Incunabula's list, which has an order control and a grid toggle only | looks and works as before |

## Approach

**One form per list.** The search row, facet panel, chip row and list sit in one `<form method="get">` whose action is
the page. Its fields are the state: `q`, one checkbox per facet option, a hidden `sort` that is always present, a hidden
`view` when not the default, and `lang` when the URL has it. No other pair of the query becomes a field: a control
named `elements` or `checkValidity` would hide the form's property of that name. Only when the facet options cannot be
read are the selected values hidden fields, so that they survive the next change; an unreadable
list keeps `sort` and `view` the same way. No control carries a query rendered into its expression. The order control
stops being a form of its own, since forms do not nest, and `role="search"` stays on the search row alone. The form must not come
between `.browse` and its grid children in the layout (it is that element, or `display: contents`). A list without an `id`
can have neither facets nor search, and no Copy link: it keeps today's order control, a plain `GET` form. A page holds
one list at most.

**One reading of the query.** The browser percent-encodes what the form sends, while the server compares facet values
undecoded today. On a page with a browse form the query is normalised once, before the store and the components read
it: `datastar`, in the fragment `page`, and empty values are dropped, the rest is re-encoded. The language and
appearance layer, the redirect to the canonical `?page=`, and `img` and `strip` on a full page read the raw query even
there. Every other page and `_compound` keep the query as written, since a reader's corrected address must keep the
other pairs as they were. The normalised query stays a query string that each reader decodes once, and the facet
reader now does. The compound reader's `?page=` is not touched. Facet keys and values are compared decoded everywhere, and every link is encoded from decoded pairs.

**Options do not move.** Each checkbox has an `id` from the list, key and value, so the morph matches it by identity: by
position, a ticked box would hand its tick to the option that takes its place. A selected option is no longer lifted out
of "Show N more"; that disclosure is rendered open when its group has a selection, as it is now.

**One endpoint, one morph.** `_facets`, `_sort` and `_search` become `_browse`. It resolves the page's data as the page
handler does, route parameters included, but never redirects, and answers a missing record or an error with a 200 that shows it. It sends one patch: the content of `main`, breadcrumb included, from
the function the full page uses. That is the largest region that changed, because Copy link is in the breadcrumb. Two small ones
stay beside it: the header's language and appearance links, which carry the query and sit outside `main` (the compound
fragment patches them too), and the reset of the "Copied" receipt, because a morph does not reset a signal.

```html
<form class="browse-form" method="get" action="/cpe/alice/characters" autocomplete="off">
  … <input type="search" name="q" data-on:input__debounce.250ms="@get('…/characters/_browse', {contentType: 'form'})">
  <section class="facet-panel page" data-on:change="@get('…/characters/_browse', {contentType: 'form'})">
    <label><input type="checkbox" name="role" value="R_01" checked> Protagonist <span>3</span></label>
```

What the vendored client (1.0.5) does, from its source, and what follows; confirm each in the browser:

- It cancels a request in flight that has the same method and URL. Form fields are not part of that key, so one endpoint
  makes the latest change win across facets, search and order.
- A value that only the triggering button carries is lost when another change cancels its request. An order row is
  therefore a `type="button"` that writes the hidden `sort` before the request, closes the panel and focuses its
  summary, through a function in `cpe.js`.
- While a form request runs, it cancels the form's `submit` event, so Enter would do nothing. The form handles `submit`
  itself and calls the native `submit()`, which fires no event.
- A morph writes an input's `value` when the attribute differs, which would undo typing. The search field needs
  `data-preserve-attr="value"`, and the panel's disclosures `data-preserve-attr="open"`. The
  search field's `×` therefore empties the field itself and then makes the form's request.

## Decisions

Balduin's, 2026-12-23: stack on #740, which sits on #751; search and order move together with the facets; checkboxes
without Apply; no URL write; chips and clears stay links; robots meta on narrowed pages; `robots.txt` unchanged.

An agent's, not seen by Balduin yet:

1. **Chips and clears navigate** instead of changing the list in place. The guidelines already place "Clear all" there,
   it removes three expressions that searched the document, and Cmd-click works. Cost: a group's "clear" low in a long
   panel returns to the top. A veto brings back an intercepted click on those links.
2. **The morph is all of `main`,** not the browse section plus a separate breadcrumb patch. Alternative: two patches.
   Cost: a larger answer, uncompressed until DEV-8658.
3. **The three fragment endpoints become one.** They are internal, so no published URL changes.
4. **No canonical link,** unlike DPE. DPE's `robots.txt` keeps crawlers off its filtered pages, so `noindex` would never
   be read there; CPE's does not, so `noindex` is read, and a canonical link beside it would contradict it.

5. **A selected option stays where it is** inside "Show N more" instead of moving up. Moving it loses the keyboard focus
   in browsers without `moveBefore`, and on unticking in all of them. The chip row still shows every selection.

## Steps

1. **One form, one endpoint** (`fix(cpe)`): the form, the checkboxes, `_browse`, encoded chip links, styles, the three
   old handlers and their helpers gone. Done when the interaction cases above hold in tests, or in the browser where a
   test cannot show them.
2. **Crawler hints** (`fix(cpe)`): the robots meta and `rel="nofollow"`. Done when the first three cases are tests.
3. **Documentation**, in the commit it belongs to: `docs/src/cpe/` (architecture, component library, config language,
   operations with a *Crawlers* section), CPE's `CLAUDE.md` and `CONTEXT.md` (old endpoints, the pitfall on disclosures in a swapped region, the list of inline
   JavaScript exceptions), and
   `docs/src/datastar.md` (placement of CPE's list, the gap list, what is now known about answers out of order).

Step 2 follows step 1. One PR. Verification uses Alice (0854) from dsp-incubator as a local, uncommitted stand-in,
because Incunabula has no facets.

**Accepted gap:** without a committed project that has facets, the Playwright suite cannot hold the in-browser cases
(quick ticks, typing during an answer, focus, Back). Router and component tests hold the rest. A faceted project in the
suite is proposed as a follow-up.
