# Building with Datastar

This page says how an interactive screen is built in this repository: which interaction patterns exist, what
each one sends and answers, and the rules that hold across DPE, CPE, DaTEI, the editor and the Mosaic tiles.
The decision that every surface is a hypermedia server is ADR-0004; this page is how that decision is carried
out. Each rule comes with its reason, so that a case the page does not cover can be decided the same way.

The rules are the target. Where the code does not follow them yet, the last section lists the gap.

## The model

- A page is a resource with a URL. The server renders it in full on a plain `GET`.
- The server owns the state and renders the view from it. The browser holds no copy of that state.
- Datastar adds two things to a rendered page: it asks the server to render a region again and morphs the
  answer into the page, and it keeps small pieces of state that only the user interface cares about.
- Everything else is the browser's: links, forms, history, scroll position and focus.

These follow Datastar's own guidance (*The Tao of Datastar*): most state lives in the backend, signals are used
sparingly, an answer morphs a large region, and navigation and history are left to the browser.

## The five patterns

Every interaction is one of these five.

When none of them gives a satisfying result, the first thing to question is the design of the screen, not the
pattern. A control that jumps after a navigation, a view that seems to need its URL rewritten, a fragment that
needs script to put the page right: each usually means the layout or the flow asks for something the web
platform does not do, and a different layout makes the plain pattern work. Change the design first. A sixth
pattern, or an exception to a rule on this page, is a decision for this page and ADR-0004, never something one
crate introduces for itself.

| Pattern | Use it when | Request | Answer |
| -- | -- | -- | -- |
| Navigate | a reload should show the same view | a link or a `GET` form; no Datastar | a full page |
| Refine in place | part of the page changes and the user stays where they are | `@get`, built from the route | one morph of the region |
| Write | the user changes stored data | `@post` with the form's fields, `retry: 'never'` | one morph of the region, or *leave* |
| Local toggle | only the interface changes (a drawer, a disclosure) | none | none |
| Client widget | a part of the page runs its own script (the image viewer) | through the widget's JavaScript API | none |

**Navigate** is the default. An interaction leaves it only for a stated gain: the user keeps the scroll
position, the focus or what they typed.

**Refine in place** covers tabs, facets, type-ahead search, paging inside a reader and lazy sections. The
control keeps a real `href` or form `action`, so a modified click (Cmd, Ctrl, Shift, middle button) opens the
view in a new tab and a crawler can follow it. Only a plain primary click is intercepted:
`data-on:click=(datastar::plain_click(action))`, without `__prevent`.

**Write** is always a `POST`, and the data travels as form fields (`contentType: 'form'`), never as signals.
The answer is the re-rendered region, also when the write is refused: the region then carries the messages and
what the user typed. When the write ends on another page, the answer is *leave* (see *Answers*).

**Local toggle** uses a signal whose name starts with `_`. Datastar never sends such a signal, so the server
cannot come to depend on it. Where the platform holds the state itself (`popover`, `<dialog>`, `<details>`),
no signal is needed.

What opens in a modal is a local toggle, and never has a URL of its own: the modal being open is not in the
address. If the content of a modal needs a link, the content gets one, as a page of its own or through a Copy
link in the modal.

**Client widget** is a subtree the server does not render again. It carries `data-ignore-morph`, and the page
talks to it through a small JavaScript API or custom events, not by reaching into its DOM.

## State and signals

- A signal holds interface state only: whether something is open, which item is highlighted, a counter the
  server computed. If the server needs the value, it is a form field.
- Every signal name starts with `_`. A signal without the prefix is sent with every request, which turns
  interface state into a hidden request parameter.
- A signal name is declared once and built from the element's id where two instances can share a page
  (`_count_<field>`). Signals are global to the page, so a bare name in a reusable component collides.
- Signal values are produced by a serializer. No handler and no view writes a JavaScript object literal by hand.

Reason: with the state on the server, a reload, a second tab and a test all see the same thing, and the page
and the fragment cannot disagree.

## Answers

- **Every fragment answer is a server-sent event stream** (`text/event-stream`). It is Datastar's default and
  the one format that carries both a morph and *leave*.
- **One morph per answer.** A handler renders the largest region that changed and sends it once. The region
  has a stable `id`, and the function that renders it is the one the full page uses. A second, smaller patch is
  allowed with a stated reason: a live region that would otherwise be announced again, or state inside a client
  widget.
- **An answer the user should see is a `200`.** Datastar applies the body of a `200` only; on any other status
  it applies nothing. A refused write, a missing record and a failing upstream are rendered into the region and
  answered `200`.
- **Leave** is the one answer that moves to another page. It is built in `shared/datastar` and is the only
  place a server answer runs script. A handler never writes `window.location` itself, and never answers a
  Datastar request with a `3xx`: the client follows a redirect silently and morphs the target into the page.
- **The page title** changes by patching the `<title>` element, not by script.
- **No answer writes the URL.** See the next section.

Reason for one morph: a handler that picks three targets has to know the page's structure, and each target is
a place where the fragment can drift from the page. One region rendered by one function cannot drift.

## The URL

Which views get a URL is decided by one test: *should a reload show this view again?*

1. **No.** Change the page in place. The URL is not involved.
2. **Yes, and a navigation does not disturb the user.** Navigate.
3. **Yes, but a navigation would lose the scroll position, the focus or typed text.** Change the page in
   place, and offer **Copy link**, which copies a URL that renders this view on a plain `GET`.

No code calls `history.pushState` or `history.replaceState`, and there is no `popstate` handler. On rung 3 the
address bar names the view the user arrived at; a reload returns there. That is the accepted cost of the rung.
Datastar Pro's `data-replace-url` and `data-query-string` are not used, and no plugin of our own replaces them.

Placement of the existing views:

| View | Rung |
| -- | -- |
| DPE project tabs | 1: in place; each tab keeps its `?tab=` link for a new tab |
| DPE search and facets | 3: in place, with Copy link |
| CPE search, facets and order | 3: in place, with Copy link; Enter submits the form and navigates |
| CPE record viewer (`?img=N`) | 3 |
| CPE book reader paging | 2 once the viewer shell keeps its place on screen (DEV-8680); 3 until then |
| DaTEI table-of-contents filter | 1: in place; Enter submits the form and navigates |
| DaTEI image opened from an edition text | 1: a modal, without a Copy link |
| DaTEI text layers hidden | 2: part of the view, carried in the URL (see below) |
| DaTEI image pane hidden | a reader's preference, in a cookie (see below) |
| Pagination, "Clear all", search submitted with Enter | 2 |
| Drawers, disclosures, viewer zoom | 1 |

Reason: the browser already keeps history, restores scroll on Back and reloads a URL. Each of those is lost
the moment script writes the URL, and has to be rebuilt by hand. Datastar's authors give the same advice.

Two facts about rung 2 are worth knowing. A navigation to a new URL always lands at the top of the page or at
a `#fragment`; nothing in the platform keeps the previous page's scroll position. So a control the user
operates repeatedly, a pager for instance, stays under the pointer only if the layout puts it at the same place
on screen before and after. And a URL with a `#fragment` that names an element makes the browser skip
`autofocus`: a navigation can land on a region or focus a control, not both.

### What should hold on the next page

Some state has to hold when the reader turns to the next page, which is a navigation, so a signal cannot keep
it. It is the server's to carry, and where it lives depends on what it changes:

- **What content is shown** is part of the view. A text layer switched off changes what a reader sees of the
  edition, and a link sent to someone else should show the same. It follows the reload test and lives in the
  URL: the control is a navigation (a link or a `GET` form), and the server renders every link and form on the
  page with it, as DaTEI does with `hide` and `hide-slot`.
- **How the page is laid out** is a reader's preference. A hidden image pane or a wider text column changes
  nothing about the content, and nobody means to share it. It lives in a cookie the server reads: the control
  is a write whose answer sets the cookie, and a page that depends on it sends `Vary: Cookie`. CPE's
  `appearance` and `lang` are such cookies. The cookie holds the choice and nothing that identifies the reader.

In both cases the page that arrives is rendered in the chosen state; nothing is switched after loading. So
neither is kept in browser storage that script applies, which would show the default first, and neither is
carried by a signal that rewrites the page's links (`data-attr:href`), which would build URLs on the client,
leave the server-rendered `href` wrong until script has run, and make a reload forget what the next page would
remember.

## JavaScript

- A Datastar attribute holds a short expression: a signal assignment, an action, or a call to a named
  function.
- An expression with more to it comes from one of two places: a typed helper in `shared/datastar` that
  generates it, or a named function in the app's script file, taking `el` or `evt`. It is never JavaScript
  written by hand in a Rust string at the place it is used.
- An expression does not search the document (`querySelector`, `getElementById`). What it needs is given to
  it: the server renders the value into the expression, or the function receives `el` or `evt`. Walking up
  from `el` or along the event's own path (`closest`, `composedPath`) is not a search; it stays inside a typed
  helper or a named function.
- A key handler sits on the element that owns the context, not on the window. Arrow keys that turn a page
  belong to the reading area and act while focus is there; a filter, a select or the image viewer elsewhere on
  the page then needs no exception. The same holds for the wheel and for any other input a part of the page
  claims.
- No inline `<script>` and no native `on*` attribute in a view.
- A function does not set what Datastar also sets. A `style.display` written by hand under a `data-show` is two
  owners for one property.
- Third-party and stateful behaviour is a client widget (above).

Reason: an expression in an attribute is not linted, not tested and not covered by the attribute check. Kept
short, there is nothing in it to get wrong. Generated in one helper, it is written and tested once, and a test
that compares markup does not break on every call site. A handler on the window has to list every control it
must not disturb, and the list grows with each new control.

A region that carries `data-ignore` is invisible to Datastar, including its own attributes. DaTEI's edition
body is one, because TEI attributes arrive as `data-*`. A `data-class` or `data-show` that should affect such a
region goes on a wrapper around it.

## Loading state and retry

- A request the user waits for shows that it is running: `data-indicator` on a `_`-prefixed signal, bound to
  `aria-busy` on the region. There are no optimistic updates; the page shows what the server confirmed.
- A write states `retry: 'never'`. Datastar's default retries a failed request up to ten times, which is wrong
  for a request that changes data.

## Accessibility

A swap in place is silent to a screen reader, because no page load announces it. Each in-place answer either
moves focus to the region that changed or updates a live region. A live region is patched from the inside, so
it is announced and not re-created.

## Mosaic tiles

A tile takes the action it should fire as a parameter and never contains a route. It declares the signals it
needs under names derived from its `id`. What a tile requires from the enclosing form is stated in its API,
not only in its documentation.

## The client and its checks

- One Datastar client is vendored and every app serves that file. Its version is the version the docs, the
  attribute check and any typed layer refer to.
- Actions come from `shared/datastar`; no view writes `@get(` or `@post(` as text.
- `check-datastar-attributes.sh` holds attribute names to the client's grammar.
- Fragment and page responses are compressed. A compressed event stream is flushed after each event.
- No page keeps a long-lived event stream open. None of our pages changes without the user acting, and an idle
  stream is cut by the load balancer.

## When a rule gets in the way

These rules are meant to make the common case obvious, not to make an uncommon case impossible. A developer or
an agent who cannot build something well within them does not quietly work around the rule in one crate, and does
not bend the feature until it fits. They stop and raise it with the owner of this page: what was wanted, which rule
stood in the way, and what was tried.

The answer is then one of three, and each of them changes this page: the design of the screen changes, a helper
is added to `shared/datastar` so the next person has a ready solution, or the rule itself is corrected. That is
how this page grows a known answer for each recurring problem.

An agent that works without anyone to ask, in a hand-off or an unattended run, does not stop the work for this.
It builds the solution that stays closest to the rules, keeps the departure in one place, and reports it to its
caller in the same three parts, naming the file and the line. The caller then decides whether it stays. A
departure that is not reported is the failure, not the departure itself.

## Open questions

These are knowingly undecided. Silence elsewhere on this page is not a decision on them.

- **A filled-screen viewer and scrolling.** With the pointer on the image, the wheel zooms the image and does
  not scroll the page. Whether wheel and drag need focus in the viewer or a modifier key is part of DEV-8680.
- **Type-ahead answers out of order.** Datastar cancels a request in flight only when a new one has the same
  method and URL. A type-ahead whose query is in the URL is not cancelled, so an older answer can arrive last.
  One whose query is a form field (`contentType: 'form'`) is: the fields are not part of that key. CPE's browse form
  works this way (`docs/src/cpe/component-library.md`, *The Browse Form*); whether the others should is open.
- **Retry on reads.** DaTEI states `retry: 'never'` on every `@get`; the other apps keep Datastar's default.
- **Unexpected failures.** What the user sees when a fragment request ends in a `5xx` or the network fails.
- **Focus after a morph.** The mechanism that focuses a patched element without server-sent script.
- **An expired session on a Datastar request.** The intended answer is *leave* to the login page.
- **Content Security Policy.** Datastar can run without `unsafe-eval` from 1.0.3 on (DEV-8661).
- **Typing.** Whether routes, signals and expressions are typed in `shared/datastar` or by adopting Locksley
  (DEV-8670, DEV-8652, DEV-8664, DEV-8665).

## Where the code does not match yet

| Gap | Where | Issue |
| -- | -- | -- |
| Fragment answers are `text/html` | editor, DaTEI | DEV-8654 |
| Several patches per answer, with scripts | DPE, CPE | DEV-8655, DEV-8656 |
| The URL is written from script | DPE tabs and facets, CPE reader, DaTEI filter and image viewer | DEV-8659 |
| A layout preference is carried in the URL | DaTEI's `pane=off` | DEV-8723 |
| Modified clicks are swallowed | CPE reader and record viewer | DEV-8695 |
| Signals without the `_` prefix | CPE record viewer; DPE `search` | DEV-8675 |
| Signal values written as JavaScript literals | CPE | DEV-8663 |
| Long expressions and native `on*` handlers | DPE search and tabs, CPE viewer controls, Mosaic combobox | DEV-8662 |
| Writes without `retry: 'never'` | editor | DEV-8678 |
| No loading state on awaited requests | editor, CPE, DPE | DEV-8679, DEV-8666 |
| A failed fragment answers a bare `4xx` or `5xx` | CPE | DEV-8676 |
| Three ways to leave a page after a write | editor | DEV-8677, DEV-8657 |
| Three copies of the client; no cache policy for it | DPE, CPE, editor | DEV-8667, DEV-8668 |
| Uncompressed event streams; no compression on the deposit host | DPE, CPE, editor | DEV-8658 |
