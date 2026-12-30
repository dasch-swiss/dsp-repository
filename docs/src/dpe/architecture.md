# DPE Architecture

The Discovery and Presentation Environment (DPE) serves research project metadata as a web application.

## Crate Structure

```
shared-metadata   The wire contract, shared with the editor
                       │
          ┌────────────┴───────────────┐
          │                            │
     shared-fair                  dpe-core
     FAIR exposure engine:        DPE's view model, repositories, data loading
     resolved graphs +            Dependencies: shared-metadata, serde, serde_json
     representation writers            │
          │                 ┌──────────┼────────────┐
          │                 │          │            │
          └─────────────────┤          │            │
                            │          │            │
                       dpe-api-oai  dpe-web   (future APIs)
                       OAI-PMH 2.0  Maud views
                       + axum
                            │          │
                            └──────────┘
                                 │
                            dpe-server
                            Route composition
                            + Datastar
                            (library; binary: access-server,
                             the Access Area's composition root)
```

- **shared-metadata**: The research-metadata wire contract, shared with the editor and living in `shared/` rather than under `areas/access/dpe/`.
- **shared-fair**: The FAIR exposure engine (ADR-0005) — one resolved graph per published object and one writer per representation over it, including the DataCite and Dublin Core mappings OAI-PMH uses. Lives in `shared/`, depends on shared-metadata only, and knows no routes.
- **shared-datastar**: Typed Datastar actions (`@get`, `@post`), spliced into Maud attribute values. Lives in `shared/` and depends on nothing.
- **dpe-core**: Framework-free domain layer. DPE's view model, repository traits, Fs implementations, and data loading over the shared contract.
- **dpe-api-oai**: OAI-PMH 2.0 endpoint (see [OAI-PMH Endpoint](./oai-pmh.md)). Depends on shared-metadata, dpe-core and shared-fair.
- **dpe-web**: A native library of [Maud](https://maud.lambda.xyz/) page and component functions (`fn -> Markup`). Imports shared-metadata and dpe-core types directly, and builds its Datastar actions with shared-datastar.
- **dpe-server**: A library — DPE's native Axum router, the `<head>`/page shell, config, and the Datastar fragment handlers, mounting dpe-web's views and dpe-api-oai's handlers. `access-server` (`areas/access/server`), the Access Area's composition root, mounts this router, owns `main`, CLI dispatch and observability init.

## Hypermedia-Driven Architecture

The DPE uses a **hypermedia-driven architecture** where the server is the single source of truth for UI state. Pages are rendered as plain HTML with [Maud](https://maud.lambda.xyz/) (a compile-time HTML template macro), and interactivity is provided by [Datastar](https://data-star.dev/) (~14KB JS) instead of a client-side framework or WASM.

**Why this approach:**
- No WASM compilation step (faster builds, no `wasm32` toolchain)
- Small client-side footprint (~14KB Datastar, no hydration bundle)
- Server controls all state (HATEOAS)
- Content and links in the first response — a crawler or harvester reads every page without running script
  (ADR-0004); interaction requires JavaScript
- Simpler mental model — HTML attributes, not reactive signals

## Rendering Model

Pages are rendered server-side with **Maud** (`maud::html!` → `Markup`). Dynamic content updates (tab switching, search autocomplete) are handled by **Datastar SSE fragments**.

```
Initial page load:
  Browser → GET /dpe/projects/ABC1 → Maud SSR → Full HTML page

Tab switch:
  Browser → GET /dpe/projects/ABC1/tab/publications (SSE)
         ← PatchElements (#project-tabs replacement)
         ← ExecuteScript (history.replaceState for URL)

Tab URL opened directly (bookmark, new tab, crawler):
  Browser → GET /dpe/projects/ABC1?tab=publications → Full page

Facet change:
  Browser → GET /dpe/projects/results?<form fields> (SSE)
         ← PatchElements (#project-results, #project-filters-clear, #project-results-count text)
         ← ExecuteScript (history.replaceState to /dpe/projects + the canonical query string)
```

## Fragment Route Convention

Fragment endpoints are plain Axum handlers that render Maud `Markup` to HTML strings and deliver them as Datastar SSE events. The full page and the SSE fragment render the `#project-tabs` morph root through the same `project_tabs` function, so the two paths cannot drift.

**Route pattern: resource-action nesting**

```
GET /projects/{id}              → Full page (Maud SSR)
GET /projects/{id}/tab/{tab}    → SSE fragment (Axum + Datastar)
GET /projects/{id}/metadata.*   → Machine-readable representation (JSON-LD, DataCite JSON)
```

Different path depths in Axum's radix trie mean no conflict and no header-based discrimination.

The one exception is the landing page's `303 See Other` when `Accept` prefers a
machine-readable representation, decided in ADR-0005
(`docs/adr/0005-fair-landing-pages-in-the-access-area.md`). It is a
redirect to a distinct URL, not a differently rendered page: the page itself is
byte-identical for every `Accept` value, and every answer from the route carries
`Vary: Accept`. See [Machine-Readable Metadata](./machine-readable-metadata.md).

## HATEOAS Tab Pattern

The server returns the **complete tab component** (tab bar + panel) in each SSE response. This means:
- Server controls which tab is active (`aria-selected`)
- Server controls which tabs are visible (e.g., hide Publications if none exist)
- Server pushes the bookmarkable URL via `ExecuteScript` + `history.replaceState`

The client never needs to track tab state — the server-rendered HTML IS the state.

## Facet Form Pattern

The project list's facets are one `<form method="get" action="/dpe/projects">` of checkboxes, not a link
per option: a link per option gives a crawler one URL per combination of a multi-select facet, which is
practically unbounded. Crawlers do not submit forms; `robots.txt` and a canonical link cover the filtered
URLs that people share (see [Operations](./operations.md#crawlers)).

- **Two query forms, one meaning.** The form submits repeated keys (`type_of_data=a&type_of_data=b`);
  bookmarks carry comma-joined values (`type_of_data=a,b`). `ProjectQuery::from_query_str` accepts both.
- **The server writes the URL.** `data-on:change` on the form fetches
  `/dpe/projects/results` with the form's fields (`datastar::get(…).form()`). The fragment patches the
  results region and the "Clear all" slot, replaces the text of the `role="status"` count (not the node,
  so it is announced), and sends `history.replaceState` to `/dpe/projects` plus
  `ProjectQuery::to_query_string()`. That string percent-encodes every value, so it needs no JS escaping.
  The form itself is never patched, so focus stays on the toggled checkbox.
- **The search box is a field of the same form.** It stands above the results and names the form in its
  `form` attribute. Its suggestions come from `/dpe/projects/search` with the form's fields
  (`form_with_id`), so their count and the "Search for" link keep the checked filters. Enter navigates to
  the page the fields describe. Datastar cancels a form's native submit while one of its requests is
  running, so the form's `submit` handler calls `el.submit()`.
- **No Apply button.** The form has no submit button; every change fetches the results. A filtered URL
  opened directly renders the full page with its boxes checked.
- **The mobile panel is the same form.** Below `lg` the sidebar is a slide-in panel. The trigger and Close
  are `type="button"`; the client-only `_filters_open` signal opens and closes it, with no request.

## Datastar Attribute Patterns

```html
<!-- Tab link: the href is the full-page URL, a plain click fetches the fragment -->
<a href="/projects/ABC1?tab=publications"
   role="tab" aria-selected="false"
   data-on:click="evt.button === 0 && !evt.shiftKey && … && (evt.preventDefault(), @get('/projects/ABC1/tab/publications'))"
   data-indicator:_tab_loading>
  Publications
</a>
```

## Datastar Attribute Conventions

- **Signal naming**: Use `_` prefix for client-only signals (e.g., `_tab_loading`). The underscore excludes the signal from server payloads.
- **Actions**: Build `@get()` and `@post()` values with `shared_datastar` (`datastar::get(…)`), never as strings. The attribute name stays a Maud literal.
- **Links stay links**: a Datastar-enhanced `<a>` that stands for a page keeps that page's `href`, so a
  crawler follows it and a new tab or a copied link opens it. A control needs no script-free path
  (ADR-0004).

## See Also

- [Project Structure](./project_structure.md) — Crate responsibilities and dependency graph
- [Testing Strategy](./testing-strategy.md) — Testing pyramid and CI pipeline
- [Operations](./operations.md) — Docker, environment variables, deployment
