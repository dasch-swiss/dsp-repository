# AI Agent Guide for DPE

DPE-specific guidance; project-wide guidance is in the top-level `CLAUDE.md`. DPE's domain vocabulary is the Access Area's, in `../CONTEXT.md`.

## Project Overview

DPE is a server-side rendered web application. Pages are rendered on the server as plain HTML with **Maud** (`maud::html!` → `Markup`) and served by **Axum**. Interactive behavior (tab switching, live search) is handled by **Datastar**, which streams HTML fragments over SSE. There is no client-side WASM, no hydration, and no islands architecture — the server is the single source of truth for UI state.

## Architecture and Structure

- **Crate structure and dependency graph**: See `docs/src/dpe/project_structure.md`
- **Architecture, rendering model, and Datastar conventions**: See `docs/src/dpe/architecture.md`
- **Testing strategy and conventions**: See `docs/src/dpe/testing-strategy.md`
- **Operations (Docker, env vars, CLI)**: See `docs/src/dpe/operations.md`

## Code Organization Patterns

### Views (`dpe-web`)

`dpe-web` is a plain library crate of view functions. Components live in `web/src/components/` and pages in `web/src/pages/`; each is a `fn(...) -> maud::Markup`. Split aggressively into small partials. Subdirectories group related pieces (e.g., `pages/project/components/`). There is no component macro and no re-export shim — import `shared-metadata` (contract) and `dpe-core` (view model) types directly.

### Routing, head, and the page shell (`dpe-server`)

`dpe-server` is a library exposing DPE's router and config, with no binary of its own. The Access Area's composition root is the `access-server` binary (`areas/access/server`); see `areas/access/server/CLAUDE.md`. Page, fragment and API routes are declared in `server/src/router.rs` (`build_router`) with the native Axum router; `access-server`'s `serve.rs` merges `dpe-server`'s router and nests CPE's, then declares the three untraced routes, `/healthz`, `/version` and `POST /telemetry/collect`, after the OTel layers:

```rust
.route("/dpe/projects", get(projects_page_handler))
.route("/dpe/projects/{id}", get(project_page_handler))
.route("/dpe/projects/{id}/tab/{tab}", get(fragments::tab_fragment_handler))
```

The `<head>` and outer HTML document are hand-written in `server/src/view.rs` (`head()` + `page()`): charset/viewport, the conditional `traceparent` meta tag, Google Fonts, the content-hashed stylesheet `<link>`, conditional Fathom, and the Datastar + telemetry scripts. Static assets are served by `tower_http::ServeDir` with an Axum 404 fallback.

### Fragments (Datastar SSE)

Fragment handlers live in `server/src/fragments.rs`. Each renders a Maud view to a string and returns a `Sse` stream of Datastar `PatchElements` (and optionally `ExecuteScript`) events. The `#project-tabs` morph root is rendered by the single `project_tabs` function in `dpe-web`, used by **both** the full page and the `/tab/{tab}` SSE route, so the two can never drift (a test pins this contract). The fragments are `/dpe/projects/{id}/tab/{tab}` (tab switch), `/dpe/projects/search` (search autocomplete) and `/dpe/projects/results` (the facet form: results region, "Clear all" slot, count text and the `replaceState` URL, rendered by the same `project_results`, `filters_clear_slot` and `results_count_text` the page uses).

## Running Tests

Rust: `bazel test //areas/access/dpe/...`. Snapshot tests use **insta**: a changed snapshot fails its test; `just snap-accept <test target>` (for example `//areas/access/dpe/server:dpe_server_test`) rewrites it from the checkout, and `git diff` is the review. Playwright: `just test-a11y-dpe` builds the release server and stylesheet and runs the accessibility spec; `just test-e2e-dpe` does the same for the facet-form spec. Every spec runs with JavaScript on; what a client without script reads is tested over plain HTTP in `dpe-server`'s handler tests. The Playwright config reads the server's path from `ACCESS_SERVER_BIN`, which the recipes set.

## When Making Changes

### Adding a Project Metadata File

Project descriptive metadata lives as JSON under `areas/access/dpe/server/data/`.

1. Add `<shortcode>_<slug>.json` under `projects/` (and any new `persons/person-NNN.json` / `organizations/organization-NNN.json`); pick new person/org ids by scanning existing internal `"id"` values, and reuse existing organizations rather than duplicating them.
2. **Every `temporalCoverage` value must resolve to a structured date for OAI-PMH.** Free-text values (e.g. `{"en": "11th-15th centuries"}`) resolve against `areas/access/dpe/server/data/temporal-coverage-enrichment.json`, keyed by the display text. Add a row with a W3CDTF range and `"source": "llm"` (e.g. `"11th-15th centuries": {"date": "1001/1500", "original_name": "11th-15th centuries", "source": "llm"}`); if the value is not a time period, use `"date": null, "source": "unresolved"`. Both `just validate-data` (`access-server validate`, over `dpe-server`'s `validate`) and the `every_committed_temporal_coverage_resolves` test enforce this, over the same `shared_metadata::temporal_coverage` resolution logic — so the two can't disagree. See `docs/src/dpe/oai-pmh.md` → *Temporal coverage*.
3. **Key order is canonical.** Top-level members must be in `ProjectRaw`'s field declaration order, nested objects in theirs, language keys alphabetical, 4-space indent, trailing newline, no explicit `null`. `editor-core`'s `canonical_round_trip` test asserts this byte-for-byte over every committed project file, so a hand-ordered file fails it rather than `just validate-data`. Don't reorder by hand: run `just canonicalize-projects`, which rewrites the files with what the editor's writer produces. Adding or removing a project file also trips `the_corpus_is_the_whole_published_set` in that test: record the new size in `areas/access/dpe/server/data/corpus-manifest.json` in the same commit. That file is the one place the corpus's size is written down — every other count in the tree is measured from the directory — and it covers `persons/` and `organizations/` too.
4. **A new `spatialCoverage` or `temporalCoverage` reference must be a bundled editor option.** Run `python3 scripts/build-coverage-vocabularies.py` (for a new period, `python3 scripts/fetch-chronontology-periods.py` first), or `editor-core`'s drift tests fail.
5. Run `just validate-data` (cross-references, temporal-coverage resolution) and `just test`.

### Adding a Project Cover Image

Drop `<shortcode>.webp` into `areas/access/dpe/public/assets/images/`. The filename **is** the lookup key: `dpe-core`'s `cover_image_cache` scans the directory at startup and matches stems case-sensitively, because `ServeDir` resolves the URL against a case-sensitive filesystem in the container. So `081b.webp` does not serve shortcode `081B`, and a stray leading space makes the file invisible to the URL while it still looks present in a directory listing (that was DEV-7128's ` 0118.webp`). A cover is optional: a project without one renders a placeholder, and no `<img>` is emitted.

BEOL's five sub-projects (`0801a` to `0801e`) share `0801.webp`: `SHARED_COVERS` in `cover_image_cache` maps them to it when they have no file of their own.

The scan runs once per process, so a file added while the server is running is not picked up until restart.

### Adding a New Component

1. Add a `fn name(...) -> maud::Markup` in `web/src/components/`
2. Re-export it in `web/src/components/mod.rs`
3. Call it from the relevant page or layout
4. Add a unit test rendering the partial and asserting on its output

### Adding a New Page

1. Add a `fn page(...) -> maud::Markup` in `web/src/pages/`
2. Export it in `web/src/pages/mod.rs`
3. Add a handler in `dpe-server` that loads data and renders the page inside the `page()` shell
4. Register the route in `server/src/router.rs`

### Adding a New Fragment Handler

1. Add the async handler in `server/src/fragments.rs`
2. Register the route in `server/src/router.rs`
3. Render the relevant `dpe-web` view function and `.into_string()` its `Markup`
4. Return a `Sse` stream of `PatchElements` (and optionally `ExecuteScript`) events

### Modifying Styles

- The single Tailwind entry is `style/main.css` (imports `tokens.css` + the Mosaic `components/components.css` barrel). Tailwind content-scans both `dpe-web` and `dpe-server`.
- Use Tailwind utility classes and the Mosaic component classes in the Maud markup; there is no DaisyUI.
- Rebuild the stylesheet with `just css` (dev, unhashed `public/assets/app.css`) or `just css-release` (content-hashed). After CSS-affecting changes, grep the built CSS for the expected classes — a class that resolves to nothing is the common footgun.

## Common Pitfalls

### Maud + Datastar attribute syntax

- Colon/hyphen attribute names are written bare (`data-on:click__prevent`, `data-bind:search`).
- **Dotted** names (`data-on:input__debounce.300ms`) must be a quoted string-literal attribute name — Maud only allows `:`/`-` between bare name fragments.
- Actions are built with `shared_datastar` (`datastar::get(…)`), never written as strings; only the attribute name is a literal.
- Maud HTML-escapes literal attribute values (`&` → `&amp;`); the browser decodes them back for Datastar — semantically identical to hand-written HTML.

### Nested `html!` as a function argument

Don't pass a non-trivial `html!` block directly into a component call
(`card(html! { … })`). Bind it to a Rust `let` first
(`let body = html! { … }; card(body)`) or extract a `fn … -> Markup`
helper. `maudfmt` only formats `html!` at Rust statement/`let` position; a block
nested as a call argument — or via Maud's in-macro `@let x = html! { … }` — is
skipped by `maudfmt` and then mangled by `rustfmt` (flat indentation,
`class = "…"` with stray spaces). Trivial one-liners like `html! { (label) }`
passed inline are fine.

### Escaping

Default `(expr)` splices auto-escape. `PreEscaped` has exactly three sanctioned sites:

1. the trusted Mosaic `IconData` SVG (`mosaic/tiles/src/components/icon/mod.rs`);
2. the leading newline the Mosaic `textarea` writes back (`mosaic/tiles/src/components/form/textarea/mod.rs`), which an HTML parser would otherwise eat;
3. the JSON-LD `<script>` in `server/src/metadata.rs`, whose only permitted input is `shared_fair::script_safe_json` — Maud escapes text inside `script {}`, which would corrupt the JSON, and that function has already replaced `<`, `>` and `&` with `\u00XX` escapes so nothing spliced can close the element or open a comment. A test in `dpe-server` greps every file under its own `src/` so `PreEscaped(` appears exactly once in the whole crate, on that splice.

The first two splice a constant; only the third takes a value derived from data.

Anything else must be an auto-escaped splice. The search-query echo (`fragments.rs`) especially: it is the one realistic XSS reintroduction.

### Styling not applying

- The stylesheet link is emitted by `head()` in `server/src/view.rs`; the href is `/assets/app.css` in dev and the discovered `app.<hash>.css` in release.
- Ensure the Tailwind build ran (`just css`, or automatic under `just dev`).

## Observability

DPE uses OpenTelemetry for distributed tracing, metrics, and structured logging. See `docs/src/dpe/observability.md` for the full developer guide.

- **OTel middleware**: `OtelAxumLayer` creates `SPAN_KIND_SERVER` spans for HTTP requests. Use `otel.kind = "internal"` on handler-level `#[instrument]` spans.
- **Telemetry collector**: `POST /telemetry/collect` is placed after the OTel layers (untraced). It converts browser beacons into OTel metrics and structured logs. Types, validation and the collector all live in the `shared-telemetry` crate (`shared/telemetry`), shared with `deposit-server`; `dpe-server` wires the route via `collector::collect_route("dpe", page_url::normalize_page_url)`, passing in its own `page_url` module (`server/src/page_url.rs`) — a shared crate cannot hold one service's route table (`docs/src/repo_structure.md` → Shared Crates), so each service normalizes its own `page.url` attribute.
- **Vendored JS**: Client-side dependencies live in `areas/access/dpe/public/vendor/`, tracked by `vendor/README.md`. No `package.json` or Node.js build step for the runtime.
- **Traceparent**: The server renders `<meta name="traceparent">` in the HTML shell for client-side trace correlation, and injects a `traceparent` response header.

## Best Practices for AI Agents

1. **Use `mosaic-tiles` components** where appropriate for consistent UI
2. **Format with `just fmt`** — runs `maudfmt` (formats `maud::html!` macro contents; stock rustfmt does not) then the pinned nightly `rustfmt`. Run at the end of your work

## Note on the Mosaic Playground

The Mosaic component playground (`modules/mosaic/playground/`) is a separate plain Axum + Maud application. See `modules/mosaic/CLAUDE.md` for its guide.
