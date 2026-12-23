# DaTEI architecture

DaTEI presents TEI editions as the Access Area's third capability
(ADR-0009): one project per route prefix under `{base}/{shortcode}`. This
page is the overview of its engine and its presenter and links the
documents that own each part. The vocabulary is in
`areas/access/datei/CONTEXT.md`; running it is [`operations.md`](operations.md).

DaTEI defines the format of a project's configuration (`datei.toml`, the
`ConfigDoc`) and reads it; who writes the file is outside DaTEI.

## The crates

| Crate | Directory | Role |
|---|---|---|
| `datei-ports` | `areas/access/datei/ports/` | the two ports, `DateiFiles` (`media` implements it) and `ProjectNames` (DPE implements it), the logical path and the shortcode; std only |
| `datei-core` | `areas/access/datei/core/` | pure engine: TEI element catalog, ODD parsing, the HTML emitter, configuration models, search tokenization, the chrome contract; no filesystem, no database crate |
| `datei-store` | `areas/access/datei/store/` | the read model's schema and every read of it: queries, the read-side viewer, the search queries, the read-only handle (`ReadModel`) |
| `datei-store-build` | `areas/access/datei/store-build/` | the Rebuild and every write to a read model: load, configuration apply, derived state, the search index and fields build, navigation preparation; no filesystem |
| `datei-web` | `areas/access/datei/web/` | the viewer and the presenter's pages (Maud); it names no database crate and reads through `datei-store` |
| `datei-server` | `areas/access/datei/server/` | activation, the follow that rebuilds an announced project in place, the router and its handlers, the search service; what `access-server` mounts |

A module path such as `ir::view_config` can exist in more than one crate:
the read side in `datei-store`, the writer in `datei-store-build`, the pure
model in `datei-core`. The documents name the file.

`just check` holds the crate boundaries: `check-datei-no-fs.sh` keeps
`datei-ports`, `datei-core` and `datei-store-build` off the filesystem and
lets only two files open a SQLite connection, `IrDb` and the pool of `ReadModel`, and `check-capability-deps.sh`
holds each crate to the third-party crates its role allows.

## Layer separation

Load, configure, derive, render and serve are distinct workflows, and each
module tree owns its layer:

- the read model and its business logic (`ir`, `odd`, `core` modules) do
  not touch rendering or output;
- processing and output (`processing`, `output`) do not touch the read
  model or business logic;
- the presenter only reads: it serves read models and writes nothing. The
  Rebuild, in `datei-store-build`, is the read model's only writer.

A change to one workflow must not reach into another. Code that both the
Presenter and the [preview](../../../areas/access/datei/CONTEXT.md) use belongs to the engine crates.

**Configuration is the only authority on rendering.** The ODD and the
Project CSS are read only to gather information and to seed a view's edited
styles, and only when a view is seeded or reseeded
(`seed_edited_css_for_new_view`, `reseed_edited_css_from_extracted` in
`areas/access/datei/store-build/src/pipeline.rs`), never in the Rebuild; they never dictate how a document is
processed into HTML or styled. A read model renders from its configuration
alone.

**`data-behaviour` is always preserved.** An ODD's `@behaviour` is TEI P5
metadata (Guidelines §23.5.4.1), informative and carrying no rendering
contract, but stamped into the DOM unconditionally. The engine does not
reimplement any processing model.

**If the engine cannot decide for certain, it emits nothing.** No guessed
CSS for a predicate it cannot evaluate, no blind fallback selector, no
behaviour name projected onto an element "just in case".

## From files to pages

1. **Activation** (`areas/access/datei/server/src/activation.rs`) lists the
   projects through `DateiFiles` once at start and builds each read model
   from empty, one at a time. Then the follow (`follow.rs`) rebuilds each
   project the port announces in place, its served model dropped first
   ([`operations.md`](operations.md), *Following announcements*).
2. **The Rebuild** (`areas/access/datei/store-build/src/rebuild.rs`) runs six
   steps over the project's files ([`file-port.md`](file-port.md)) and its
   configuration document: load the edition files (with the ODD and Project
   CSS), apply the configuration, compute derived state, load the driving
   files, TOCs and image maps, build the search index and the fields,
   prepare the navigation. The read model is never shipped or prebuilt.
3. **Load** walks each edition file into rows (`nodes`, `attributes`,
   marker classes, whitespace gaps, durable ids); the ODD is read only for
   preset hints and stamped markers ([`whitespace.md`](whitespace.md),
   [`corpus-shape.md`](corpus-shape.md)).
4. **Render** — the viewer ([`viewer.md`](viewer.md)) and the HTML emitter
   (`processing::dom_generator_ir`) turn read-model rows into HTML, never
   reading XML.
5. **Serve** — `datei-server` answers GET requests over a pooled read-only
   connection per project, and the host mounts its router at the base.

## Routes

Every route is a GET, registered without the base and nested at it by the
host (`routes()` in `areas/access/datei/server/src/serve.rs`, the one place
that lists them). `{shortcode}` names the project; the project name shown
comes from the `ProjectNames` port.

| Route | Answers |
|---|---|
| `{base}/_static/{*path}` | the chrome stylesheet (`style.css`), the Datastar client (`datastar.js`) and the bundled fonts (`fonts/{file}`), from a fixed table |
| `{base}/{shortcode}` | the project page: its landing TOC, else its views ([`toc.md`](toc.md)) |
| `{base}/{shortcode}/theme.css` | the project's theme stylesheet; 404 without a theme |
| `{base}/{shortcode}/logo.svg` | the theme's logo; 404 without one |
| `{base}/{shortcode}/search` | the reader search ([`search-index.md`](search-index.md)) |
| `{base}/{shortcode}/search/popover` | a view-scoped search's results, as a fragment |
| `{base}/{shortcode}/{view}` | a view, at its first unit, or at `?n=`, `?at=` or `?w=` |
| `{base}/{shortcode}/{view}/css` | the view's Applied CSS |
| `{base}/{shortcode}/{view}/units` | the unit filter's list (`?n=`, `?q=`) |
| `{base}/{shortcode}/{view}/toc` | the entries of the view's navigation panel for the addressed unit (`?w=`, `?n=`), narrowed by `?toc-q=`, as a fragment; 404 when the view has no fast filter ([`toc.md`](toc.md), "The panel") |
| `{base}/{shortcode}/{view}/chunk/{n}` | the unit at position `n` ([`display-units.md`](display-units.md), "Routing") |

There is no overview at `{base}/`. What matches no route gets DaTEI's 404,
and the project gate answers a project that is not ready with 503 and an
unknown shortcode with 404 ([`operations.md`](operations.md)).

## Understand the DOM

The rendered HTML is a faithful, styleable mirror of the source. These rules
are the contract between it and the CSS an edition is styled with; the
render contract in full is in [`viewer.md`](viewer.md).

### Every TEI element becomes `<tei-{name}>`

Each TEI element renders as a custom element named `tei-` + the lowercased
element name, including elements with no visual role (`<TEI>` → `<tei-tei>`,
`<text>` → `<tei-text>`). A foreign-namespace element is `<tei-x-{name}>`.
Nothing is dropped. Names the edition emits are built in
`areas/access/datei/core/src/prefix.rs`: `tei-` names TEI elements only, and
everything DaTEI emits on its own account is `datei-{group}…`.

### DOM equivalence

The DOM stays structurally equivalent to the XML. A split chunk is the
source tree reconstructed over its range: the elements open at the cut are
reopened, every element sits under its source parent, so descendant CSS
selectors still match across a split ([`milestones.md`](milestones.md),
§3).

### Every TEI attribute becomes `data-{name}`

All attributes are kept verbatim as `data-` attributes, `:` written as `-`:

```xml
<date when="1834-08-08" cert="high">8. August</date>
```
```html
<tei-date data-when="1834-08-08" data-cert="high">8. August</tei-date>
```

### ODD behaviours become `data-behaviour`

Processing-model behaviours from the ODD are kept as `data-behaviour="…"`
(and, for a TEI-Publisher-derived ODD, `data-pb-level="…"`). They are
styling hints only: the viewer never maps them to semantic HTML elements.
Style them with attribute selectors: `tei-head[data-behaviour="heading"]`.

### Marker classes

`data-*` attributes carry TEI semantics; most classes exist for CSS
specificity, not meaning:

- `datei-no-{attr}` — cascade-preservation markers. An ODD's `<model>`
  blocks are first-match-wins and CSS has no such gate, so load stamps these
  markers on nodes (`node_marker_classes`) and the generated CSS reproduces
  the order through specificity. The reserved marker prefixes
  `datei-behaviour-*` and `datei-level-*` are projected to `data-behaviour`
  and `data-pb-level` instead of a class.
- `datei-grid*` and `datei-slot-*` — page-setup layout classes.
- `datei-highlight` — the per-request highlight marker, never persisted.

### Grid and slot naming

| Class | Where | Purpose |
|---|---|---|
| `datei-grid` | the grid's container `<div>` | the grid itself (`display: grid`) |
| `datei-grid-cell` | every cell `<div>` | a handle for all cells |
| `datei-grid-cell-r{row}-c{col}` | every cell `<div>` | a per-cell styling handle, 1-based, matching the inline `grid-row` / `grid-column` |
| `datei-slot-{token}` | every element in a slot's subtree | which slot a subtree belongs to: `tei-p.datei-slot-lead` |

A slot name is its class token: lowercase ASCII letters and digits with
single hyphens between them (`main-text`, `v2`), unique per view. The same
rule holds for DaTEI Table names, Table row names and driven band names.

### Nothing is hidden

Elements a publisher would omit are kept and hidden with CSS rather than
removed, so the DOM and its semantics stay whole.

### Every element carries a durable `id`

The first occurrence of each node in an HTML page carries
`id="{durable_id}"`. A durable id is `{file-token}~{body}`: the first 12 hex
characters of the SHA-256 of the file's logical path, and the element's
`@xml:id` when the edition named it, else an element ordinal
(`areas/access/datei/core/src/ir/durable_id.rs`). It is computed once at
load, stored in `nodes.durable_id` and read verbatim; its shape is never
parsed by a consumer. It survives a rebuild from the same files, unlike a
unit position, so it is what `?at=` resolves and what a citation holds. It
is a plain HTML `id`, so a `#fragment` scrolls to it.

## The URL surface

What state a presenter URL carries. The preview reads the
same highlight and reading-state parameters through the same code
(`HighlightSpec`, `CarriedQuery`), under routes of its own.

| Parameter | Meaning | Missing or invalid |
|---|---|---|
| `/chunk/{n}` | the unit at position `n` in the view's display order | non-numeric → rejected by the path extractor; out of range → 404 |
| `?n=` | the unit at this position; what the unit filter submits to `{base}/{shortcode}/{view}`. Beats the path position, beaten by `?at=` and `?w=` | not a number → ignored; out of range → 404 |
| `?at=` | the unit that renders this durable id (in a `file_driven` view the lowest window holding it, painted or not); beats `?n=` and the path position. In a chunked view a relocation slot may place a node in another unit; the earliest of the positional and relocation units wins | a durable id that does not resolve falls back to `?n=`, else the path position; never a 404 |
| `?w=` | a `file_driven` view's window, by the `<linkGrp xml:id>` its driving file declares; beats `?at=` and `?n=` | an id the view does not declare → 404: a window id names the unit itself |
| `?elem=` | highlight selection: a TEI local name, case-insensitive | empty → no selection |
| `?attr=` + `?attr-value=` | highlight selection as a pair (`xml:id` is not reachable this way) | one of the pair alone → no selection |
| `?hi=` | whether to apply the selection: on only for the literal `true` | any other value is off, never an error |
| `?hide=` | comma-separated witness ids: a `file_driven` window marks their columns `hidden` (still painted) | unknown ids are inert; the value is canonicalised to the view axis's order |
| `?hide-slot=` | comma-separated hideable slot names, left out of the grid; `div.datei-grid` carries `data-hidden-slots` | unknown names ignored; canonicalised to the grid's order |
| `?panel=` | the side panel: `finder`, `toc` or `none` ([`toc.md`](toc.md), "The panel") | an unknown value is ignored |
| `?toc-open=` | the TOC groups a reader opened, a comma list of group keys | — |
| `find.*` | the finder's state ([`finder.md`](finder.md)) | see there |
| `?focus=` | the id of the element the page autofocuses, compared only with the ids the page renders; carried only by the link or form that sets it | an id no rendered element has is ignored |

Every parameter is read as a string and interpreted leniently, so a stale
bookmark degrades to a usable page, never a 400 or a blank one. The
highlight selection and `?at=` are portable between the presenter and the
preview: `HighlightSpec::to_query_suffix` and
`CarriedQuery::to_query_suffix` are the single writers both use, and
`CarriedQuery::for_view` puts `hide` and `hide-slot` in the view's order and
drops names the view does not have.

## Chrome and themes

The presenter's own look — header, toolbars, panels, popovers and
search — is `areas/access/datei/server/src/serve/chrome.css`, served
as `{base}/_static/style.css`, apart from the edition's CSS. Every chrome
rule reads the `--datei-*` tokens its `:root` defines and is scoped under
`.chrome` (the global popover frame and backdrop excepted).
`chrome_stylesheet_tests` in `serve.rs` hold `:root` equal to the chrome
contract's `TOKENS` (names, order, defaults) and fail on a colour literal,
font family or font size outside `:root`, or on a token `:root` does not
define.

Every page's head declares the cascade layers first, lowest first:
`datei-content`, `datei-edition`, `datei-chrome`, `project`
(`LAYERS` and `page_shell_with_head` in
`areas/access/datei/web/src/presenter/mod.rs`). `chrome.css` is a
`@layer datei-chrome` block followed by a `@layer datei-content` block
(the defaults the edition's CSS overrides), and any stylesheet a page adds
joins a layer, since an unlayered one outranks them all.

A project's `[project.theme]` restyles the chrome through the chrome
contract (`areas/access/datei/core/src/chrome_contract.rs`): its tokens,
and the `data-datei-part` parts with their states, which the presenter
writes only through `part_attr` and
`areas/access/datei/server/tests/chrome_parts.rs` checks on rendered pages.
Tokens and parts are a contract with every edition's theme: a part moved to
another element changes what a theme styles, and a new, removed, renamed or
retyped token or part changes the contract's fingerprint, which its insta
snapshot and the theme fixtures (`areas/access/datei/core/tests/fixtures/themes/`)
guard. `chrome_theme::validate` (`areas/access/datei/core/src/chrome_theme.rs`)
checks a theme, keeping what is valid; the presenter serves it from
`areas/access/datei/server/src/serve/theme.rs`. `chrome_contract::json_schema`
gives the theme's JSON schema.

## Where to read before changing code

| Before touching | Read |
|---|---|
| the viewer, the render contract, entity and reference links, the edition header, fonts | [`viewer.md`](viewer.md) |
| `view_config`'s unit kind and chunking, `container`, a driven view's windows | [`display-units.md`](display-units.md) |
| `chunk_orders`, `chunk_labels`, `materialise`, `chunk_label_persist`, `repopulate_layer_b` | [`chunks-two-layer.md`](chunks-two-layer.md) |
| split routing, milestone stamping and carry-in, value variants | [`milestones.md`](milestones.md) |
| `ir::toc`, `toc_read`, the landing page and the panel | [`toc.md`](toc.md) |
| `ir::image_map`, `ir::image_table`, `ir::image_resolve`, `ir::image_query` | [`images.md`](images.md) |
| `ir::search_strings`, `ir::search_index`, `ir::search_query`, result sets, dimensions, the search service and pages | [`search-index.md`](search-index.md) |
| `ir::registers`, step C of `ir::resolve`, entity links | [`registers.md`](registers.md) |
| `ir::fields`, `ir::fields_index`, the `finder.*` keys | [`fields.md`](fields.md) |
| `serve::finder`, `presenter::finder`, `reading_state` | [`finder.md`](finder.md) |
| load's whitespace handling, `content_model`, `spacing`, `processing::whitespace`, `processing::hidden_forms`, `query::element_text_run` | [`whitespace.md`](whitespace.md) |
| `config::realisation`, `processing::realisation`, `processing::substitution`, the level stamp | [`realisation.md`](realisation.md) |
| `datei-ports`, `files`, the ODD chain | [`file-port.md`](file-port.md) |
| a preset, a list size, or a per-file or per-element scan | [`corpus-shape.md`](corpus-shape.md) |
| activation, the read-model directory, the Rebuild marker | [`operations.md`](operations.md) |
