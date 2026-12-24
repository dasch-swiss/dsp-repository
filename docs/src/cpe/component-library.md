# CPE Component Library

CPE's pages are built from its own component library, `cpe-components` in `areas/access/cpe/components/`: Maud
functions that render what `cpe-core`'s IR describes, and the stylesheets their markup is written against. It is
not Mosaic. Where it sits among CPE's crates is on [CPE Architecture](./architecture.md).

## The Components

The generic components are the modules of `component`: the editorial and narrative renderers (`editorial`,
`narrative`, `markdown`), the resource list with its facet panel and search bar (`resource_list`, `facet_panel`,
`search_bar`), the record with its media viewer (`resource_detail`, `media`), the compound viewer, which is the book
reader, with its page picker (`compound_viewer`, `page_picker`), the annotation register (`annotation`), the crumb line
and its data links (`breadcrumb`, `data_links`, `data_entries`), and the value and link renderers (`values`, `links`).
`values` imports no other component, since the others all read values through it.
Each takes the data `cpe-store` fetched for it and a `context::RenderContext`, reads nothing itself and renders
synchronously. `component::dom` holds the DOM ids and DataStar expressions more than one component writes or reads.

The strings of the interface itself, in each of CPE's languages, are `chrome::ChromeMsg`: an engine string that varies
by language is added there, not as a local helper in a component. What a project's KDL declares (`chrome {}`,
`labels {}`) is the project's.

A component one project needs and no other lives under `component::project::<project>` and is found through a row of
`PROJECT_RENDERERS`, keyed by project id and name. Its validation half is `cpe-core`'s
`validate/project_components.rs`, which keeps the two tables in step. Incunabula's are `showcase` and `timeline`.

No playground shows the components. Their markup is pinned by the crate's insta snapshots and `cpe-web`'s, and what a
browser does with it by the Playwright suite in `areas/access/cpe/web-e2e-tests/`
(`just test-e2e-cpe`; `just test-a11y-cpe` for axe alone).

## The Stylesheets

The seven stylesheets are plain CSS in `components/style/`, written by hand on custom properties, with no Tailwind
and no build step. `cpe-server` compiles them into the binary and serves them under `_static/cpe/`; `cpe-web`'s
`document_head` links them in this order:

| File | What it holds |
|------|---------------|
| `tokens.css` | The design tokens: the primitive scales, the semantic roles the components use, and the few a project may set (accent, typeface) with the light and dark appearance |
| `shell.css` | Base typography and the page shell: header, header menu, main, footer, the language switcher, the skip link |
| `editorial.css` | The narrative pages and the overview |
| `record.css` | The record and its document, the compound viewer and its contents rail |
| `grid.css` | The layout grid and the layout contract below |
| `media.css` | The record viewer and the image strip, and `.pg`, the one-at-a-time pager |
| `incunabula.css` | Incunabula's per-project components, one block each |

Every page links the first six. A project's own stylesheet, such as `incunabula.css`, is linked last and only on that
project's pages, its 404 included; the overview, CPE's own 404 and the offline page link none. The project ids and
their files are `PROJECT_STYLESHEETS` in `components/src/component/project/mod.rs`, beside the per-project
components' registry.

The search field's active look and its `×` follow `:placeholder-shown`, so they need a `search-bar` with a
`placeholder=`.

`grid.css` owns layout and alignment; the others keep typography and ornament. A stylesheet change is not caught by a
snapshot: `cpe-web`'s tests read four of the files to hold a few breakpoints and class names to the Rust code, and the
Playwright suite and a look in the browser cover the rest.

## The Layout Contract

The header, the crumb line, the page and the footers share one frame: `max-width: var(--shell-max)` (137.5rem, the
gutters included), centred, with `padding-inline: var(--gutter)`. The frame fills the window up to 2200px, and no
breakpoint changes it. Inside it, `.page` is a 12-column grid; a child that is not placed spans all twelve.

- **Every top-level component root carries `.page`**, on every branch, the empty and not-found ones included
  (`article.record.page`, `section.resource-list-section.page`, `article.compound-viewer.page`). A root without it
  is not centred and its content touches both edges of the window.
- **A single reading column adds `display: block`** to its `.page`, as `.editorial.page` and `.compound-viewer.page`
  do, and caps its text at `--read`.
- **A figure block carries no `.page`**: a component that renders only inside a narrative section (`div.cases`,
  `ul.editions`, `ul.strips`) is centred by that narrative's `article.editorial.page`. Its required `section=`
  (`require_section` in `cpe-core`'s `validate/showcase.rs`) keeps it out of an unslotted render.
- **A constrained dimension never grows in a narrower media query.** A `max-width` or `max-height` holds or shrinks as
  the window narrows.

The contents rail of the book reader (`.cv-toc` in `record.css`) is a grid of `minmax(12rem, 16rem) minmax(0, 1fr)`:
`minmax(0, …)` lets the reader shrink below its widest content, so the page never scrolls sideways. At 860px and below
it is one column: above the reader, a closed disclosure (`details.cv-toc__disclosure`, holding only its summary) names
the part count and the current entry, and the list, the disclosure's next sibling, is hidden until the summary opens it.
The list sits outside the `details` so that the rail above 860px needs no `::details-content` support and looks the
same in every engine. A chapter turn renders the disclosure closed again. When a rail follows a narrative intro, the
intro starts at the frame's edge with the rail (`editorial.css`). `rail-layout.spec.ts` measures both, and where the
list sits, at eight widths.

## The Seam to Mosaic

Mosaic (`mosaic-tiles`) is the design system DPE and the editor use. CPE does not use it: its editorial register is
its own (ADR-0007). No CPE crate depends on a Mosaic crate, and no `modules/mosaic/` target grants a CPE package, so
such an edge fails Bazel's analysis. A component CPE needs is written here, in `cpe-components`, even where a Mosaic
tile looks close.

## The Browse Form

A resource list with an `id` stands in one `GET` form with its search row, its facet panel and its chips
(`browse_form`). The form's fields are the view, and its `action` is the page, so what the form sends is the query of
a URL that renders the same view.

- **Every field has one owner.** `q` is the search field's, each facet option is a checkbox named by its property,
  `sort` is a hidden field of the order control and `view=grid` one of the view toggle. The form carries
  `lang` as a hidden field and no other pair of the query: a control's `name` hides the form's property of that name,
  so a stray `elements=1` would break the scripts that read the form (below, on DataStar's client). `page` is never a field, so a changed view
  starts at its first page. When the facet options cannot be read, a message takes the panel's place and the selected
  values are hidden fields, so the next change keeps them. A list that cannot be read keeps `sort` and `view=grid` the
  same way.
- **A changed field asks for the view.** The search field (after a pause), the facet panel, the order rows and the
  `×` make the same request, the form's fields to `<page>/_browse`. The answer is the content of `main`, rendered by the function
  the full page uses, with the header's language and appearance links, which carry the query, and the reset of the
  "Copied" receipts beside it. The URL does not change; **Copy link** in the crumb line names the view.
- **Enter and the arrow navigate** to the view's URL. Chips, "clear", "Clear all", the pager and the view toggle are
  links: `href_without` builds the chips and clears from decoded pairs, the pager and the view toggle edit the encoded
  pairs of the normalised query.
- **The query is read decoded.** `normalize_query` (`cpe_core::util`) drops empty pairs, which a submitted form is
  full of, and re-encodes the rest once. On a page with a browse form, the page handlers (`page_query`) and `_browse`
  do this before the store reads the facets, the search and the order, and before a component builds a link. These
  read the raw query even there: the language and appearance layer, the redirect to the canonical `?page=`, and, on a
  full page, `img` and `strip`. Every other page, and `_compound`, which drops only the `datastar` marker, keeps the
  query as written: a reader corrects the address of an unknown `?page=` and leaves the other pairs alone.

What DataStar's client (1.0.5) does, and what the markup does about it:

- It cancels a request in flight only when the new one has the same method and URL, form fields not counted. One
  endpoint therefore makes the latest change win, whichever control made it.
- The value of the button that made a request is lost when another change cancels that request. An order row is
  `type="button"` without a `name` and writes the hidden `sort` before it asks (`cpe.chooseOrder`).
- While a form's request runs, it cancels the form's `submit`. The form handles `submit` itself and calls the native
  `submit()` (`cpe.navigateToView`), which fires no event.
- A morph writes an input's `value` and a disclosure's `open` from the answer. `data-preserve-attr` on the search
  field keeps what was typed since, and on the disclosures of the panel, the order control and the crumb line's
  dataset row what the visitor opened or closed.
- A live region announces a change only if it was rendered before. The chip row is there without chips too, without
  height and margin but never `display: none`.
- A morph matches elements by `id` first. Each checkbox has one, from the list, the property and the value, or a tick
  would pass to the option that takes its place. For the same reason a selected option keeps its place inside "Show N
  more" instead of moving up, which would lose the keyboard focus.
- It reads the form's properties while it binds, sends and morphs it, and so do `cpe.js` and the image viewer. A field's
  `name` hides the form's property of that name, inherited ones included, so `RESERVED_FACET_PROPERTIES`
  (`cpe-core`'s `validate.rs`) refuses a facet property named like one a script reads or calls, and `submit`, which no
  script reads now and which would break any later `form.submit()`. The list is those names and not every property a
  form has, which would refuse `role` and `title`. `form-properties.spec.ts` records what the scripts read on the form
  in a browser and fails on a name the list lacks, for example after an update of DataStar.

`autocomplete="off"` on the form keeps the browser from restoring old ticks beside a list that does not match them
on Back. A list without an `id` has no form around it: its order control is a plain `GET` form of its own.

## JavaScript

A page's content and its links to other pages are in the first response (ADR-0004); DataStar
(`public/vendor/datastar.js`) adds the fragment swaps and the interactions. The rule for JavaScript in the Rust code:

- **No inline `<script>`, and no `ExecuteScript`.** A page's behaviour is in `data-*` attributes and static files.
- **A short expression stays in its `data-*` attribute.** A DataStar action (`@get`) is built by `shared-datastar`;
  `just check-datastar-attributes` fails on one spelled out in a template.
- **A long one goes to `public/cpe.js`**, CPE's own script, as a function on `window.cpe`. A function there sees
  neither DataStar's signals nor its actions: it takes `el` or `evt`, and the ids it needs, and returns values; the
  attribute keeps the signal writes and the action. Today it holds the annotation arrival (`cpe.arrival`), the page
  picker (`cpe.pickerToggle`, `cpe.pickerTarget`), the browse form (`cpe.chooseOrder`, `cpe.clearSearch`, `cpe.navigateToView`) and the viewer's error state, which
  uses three: `cpe.viewerErrorStatus` reads the HTTP status, a number or `0`, from the image viewer's `viewer-error`
  event; `cpe.viewerFailedStatus` reads it, at hydration, from the marks the image viewer leaves on its element when
  it failed before DataStar listened (`-1` when it has not failed); and `cpe.viewerRetry`, Try again on the stage
  message, moves focus to the canvas and reopens the image. Its header lists the
  classes and attributes it reads, which the Rust markup writes; `cpe_js_header_selectors_occur_in_a_reader_or_a_browse_page` in
  `cpe-web` holds the list to a rendered reader page and a rendered browse page. `document_head` loads it with `defer` before
  DataStar's module script, so `window.cpe` exists when a `data-init` runs. Biome lints it (`just lint-e2e`).
- **The reader's arrow keys come from `shared-datastar`** (`page_keys`), as DaTEI's do. They turn the page in the
  `pages` layout and the chapter in the `contents` layout while focus is in the reader: the article's own `keydown`
  makes the request a click on the pager's step makes, once nothing around the focus scrolls further that way.
  The stage and the page picker keep the arrows for themselves
  (`keep_arrow_keys` on each), so a new part of the reader that uses them does the same. The pagers' step links carry
  `aria-keyshortcuts`, and a keycap beside each arrow (`.pg__key`, `aria-hidden`) shows only while the reader holds
  focus, on a fine pointer, and not while the image viewer or the page picker holds it. The `contents` chapter head
  repeats the steps in a compact `.pg--head` without `rel`, so each article keeps one `a[rel=prev]` and one
  `a[rel=next]`.
- **The listed exceptions stay inline**, short behaviour DataStar cannot express: the clipboard copy
  (`breadcrumb.rs`, `data_links.rs`), Escape, outside-click and focus-out on disclosures (`dom.rs`), the header menu, and the crop-error marks and the record viewer's
  thumbnail-error marks (`web/src/page.rs`, `dom.rs`, `showcase.rs`, `media.rs`).

Two places do not follow the rule yet: the viewer's bar and rail controls in `media.rs` call into the image viewer
from their attributes (its error state goes through `cpe.js`, above), and `cpe-server`'s `router.rs` sends an `ExecuteScript` with the compound viewer's fragment, which waits
for #582.

Rendered Markdown, and nothing else, reaches the markup through `PreEscaped`. The number of call sites per file is pinned by
`pre_escaped_call_sites_match_the_pinned_table` in `components/src/lib.rs`, so a new one is a reviewed change to
that table.
