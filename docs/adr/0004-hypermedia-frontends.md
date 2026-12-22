# Every user-facing surface is a hypermedia server

Every user-facing surface in this repository, meaning every capability with a screen in any area's modulith
(DPE, CPE, identity and the editor among them), is a server-rendered HTML application. Pages are rendered on the
server with Maud and served by Axum, the server is the single source of truth for UI state, and interactivity
comes from Datastar, which patches server-rendered fragments delivered over server-sent events. There is no client-side framework, no WASM bundle, no client-side router or state store, and
no backend-for-frontend layer between a browser and the server that owns the data. A command-line client such
as dsp-cli has no screen in this sense and is outside this decision (ADR-0002). How a screen is built on these
rules (the interaction patterns, what a request sends and an answer carries) is `docs/src/datastar.md`. The
rules, phrased so a violation is describable in code:

- Views are `fn(...) -> maud::Markup` in a `web` crate; the capability's entry crate composes them into routes
  (ADR-0003). No template engine other than Maud, no JavaScript framework dependency in any `public/vendor/`
  directory other than the Datastar client.
- Every URL that renders a page is bookmarkable and renders the full page, its content included, on a plain
  `GET`. Navigation between pages is a plain link with an `href`.
- No code writes the browser's URL or history: no call to `history.pushState` or `history.replaceState` and no
  `popstate` listener, in a view, a script file or a server answer. Whether a view has a URL follows from one
  test, whether a reload should show it again. If not, it changes in place. If so, it is reached by a
  navigation; where a navigation would lose the user's scroll position, focus or typed text, it changes in
  place and offers a link that renders it on a plain `GET`.
- Interaction may require JavaScript. A control that Datastar drives needs no second, script-free path: a write
  answers Datastar's request only, and no handler renders a write a second way for a plain form post.
- A fragment endpoint renders the same Maud function the full page uses for that region, so the two cannot
  drift.
- Every state change is a `POST`; a `GET` never writes.
- No page depends on script to show its content: what a reader or a harvester reads is in the HTML of the first
  response. CPE's deep-zoom image viewer upgrades a plain `<img>`, which is what a client without script reads.
- A page is never rendered differently by header. Machine-readable representations are dedicated URLs beside
  the page; the one negotiation step, a `303` on `Accept`, is decided in ADR-0005.
- Every surface with a screen has an end-to-end suite that runs its journeys in a browser with JavaScript, and each
  journey asserts the outcome of its action (the stored value after a reload, the server's answer, the new URL),
  because a snapshot test cannot see a control that Datastar has made inert. What must be in the first response
  for a client without script is tested with a plain HTTP request, not a browser.

Rationale, in the order it matters: a humanities archive is meant to be read for decades, and plain HTML with
server-owned state is the one frontend technology with that track record — a framework's rendering model, build
toolchain and hydration contract are what rots first (Longevity over features). With the server authoritative,
every page is a resource with a URL and one request away, which is what makes pages citable, cacheable and
testable with a browser and nothing else (Server authority; URL-based navigation). Not every view is a page: a
view the user reaches by changing a page in place has no URL of its own, and the address bar then names the
page it was reached from. Keeping the address in step by script would mean rebuilding in each application what
the browser does for a navigation (history, Back, the restored scroll position), which is why a view that must
survive a reload is a navigation and nothing writes the URL. Interactivity stays contained
in the fragment it enhances rather than leaking into a client-wide state model (Contained interactivity). And
the code stays legible: an agent or a reviewer reads one Rust function and knows what the browser receives, with
no compiler-generated client, no hydration boundary and no second language to keep in sync (Explicit over
magic).

JavaScript is a precondition, not an enhancement. Every browser that reaches the platform runs it, so a
script-free path for each control serves no reader; it doubled every write handler and every end-to-end journey.
The clients that do run no script are machines (crawlers, FAIR assessors, metadata harvesters), and they read
content and follow links; they do not operate controls. The rules above keep what they read in the first response.

FAIR is the fourth reason, and it is what ADR-0005 builds on: FAIR assessors and metadata harvesters read the
HTML and the headers the server sent and execute no client application, so with a server-rendered page
machine-readability is a matter of what the one response carries, while a client-rendered shell would need a
second rendering path built for machines alone.

## Considered Options

- **Server-rendered hypermedia with Datastar (chosen).**
- **A single-page application** (an Angular or React client over a JSON API, as the active-research platform's
  frontend is built) — rejected: the client owns state the server must mirror, every screen needs an API
  contract and a second codebase, and the result is neither citable by URL nor readable without the framework
  it was built with.
- **Leptos with islands and a WASM bundle** — rejected: a wasm32 toolchain and a hydration contract for every
  interactive piece, a large client bundle, and a rendering model split between two runtimes, which together
  cost more than the interactivity they buy.
- **A script-free path for every control** (each Datastar control backed by a working submit button or link, each
  write rendered a second way for a plain form post, every journey tested again with JavaScript disabled) —
  rejected: no browser that reaches the platform runs without script, and the machines that do never operate a
  control, so the second path doubles the write handlers and the end-to-end suite for no reader.
- **A backend-for-frontend per surface** — rejected: an extra deployable and an extra store per screen with no
  owner of its own; the hypermedia server that owns the data serves the browser directly.

## Consequences

- Datastar's attribute syntax is a compile-invisible contract: a wrong delimiter, an unknown plugin or a bad
  modifier renders fine and does nothing. Actions (`@get(…)`, `@post(…)`) are typed: they come from the
  `shared-datastar` crate and are spliced into the attribute value. Attribute names are Maud literals and
  cannot be typed, so `.github/scripts/check-datastar-attributes.sh` holds every Datastar-shaped `data-*` name in
  production code to a whitelist grammar and rejects a raw action; `just check` fails on either.
- The gate does not catch a misspelled key-less plugin (`data-sigals=` reads as a custom `data-*` attribute), the
  hyphen-named plugins (`ignore-morph`, `json-signals`, `preserve-attr`), an action built through `PreEscaped`
  or a computed method name, or JavaScript inside an attribute value. The end-to-end journeys' outcome
  assertions are the backstop: a journey that only checks that a control rendered does not catch an inert one.
- Accessibility is a server-side concern and lives in the components a page is built from: the Mosaic tiles,
  and CPE's own component library (ADR-0007). That is why the tiles carry the semantic methods and the a11y
  suites run on tile changes.
- A capability that needs rich client behaviour argues for a contained enhancement inside one fragment, not for
  a framework; if that argument ever fails, the decision to revisit is this ADR, not a dependency added in one
  crate.
- Machine-readable metadata is a head-and-headers concern of the landing page plus dedicated URLs (ADR-0005),
  which only a server-rendered page can satisfy by construction.

Not yet in code: the editor's fragment answers, and DaTEI's two fragment endpoints in `datei-server`, the search
popover (`{base}/{shortcode}/search/popover`) and the unit list (`{base}/{shortcode}/{view}/units`), are
`text/html`, not server-sent events (DEV-8654).

Not yet in code: the URL is written from script by DPE's tab and facet answers (`dpe-server`), CPE's book reader
(`cpe-server`, `cpe-components`), DaTEI's table-of-contents filter and image modal (`datei-web`) and the
shared image viewer's triggers (`shared/image-viewer`) (DEV-8659).

Not yet in code: DaTEI has no end-to-end suite; ADR-0009 accepts that (not scheduled).

Enforced by: `check-datastar-attributes.sh` (static-analysis); the outcome assertions of the end-to-end suites in
`areas/deposit/editor/web-e2e-tests`, `areas/access/dpe/web-e2e-tests` and `areas/access/cpe/web-e2e-tests`, and
DPE's plain-HTTP tests of the first response (static-analysis); review for the absence of a client framework, a
BFF, a second, script-free write path and a write to the URL or history (review).
