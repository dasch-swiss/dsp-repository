---
title: "fix: CPE reader follow-ups — rail, title, arrow keys, viewer error, compound-reader validation, style.css decision"
type: fix
date: 2026-12-04
author: "Balduin Landolt"
status: implemented
repository: dasch-swiss/dsp-repository
linear: DEV-8028
linear_project: Harden the CPE engine
---

# fix: CPE reader follow-ups — rail, title, arrow keys, viewer error, compound-reader validation, style.css decision

## Overview

Three Linear issues of the project *Harden the CPE engine*, all decided with the owner on 2026-12-04:

| Phase | Change | Linear | Commit |
|---|---|---|---|
| 1 | Warn when an `incoming-links` row links into a compound parent whose detail page hosts no reader | DEV-8085 | `feat(cpe): …` |
| 2 | The docs say a per-project `style.css` is not supported yet, and what it needs | DEV-8086 | `docs(cpe): …` |
| 3 | The page title has a fluid size and hyphenates at 320 px | DEV-8028 point 2 | `fix(cpe): …` |
| 4 | On narrow screens the contents rail is a closed disclosure above the reader | DEV-8028 point 1 | `fix(cpe): …` |
| 5 | Left/Right turn chapters in the contents layout; a keycap cue while the reader has focus | DEV-8028 point 3 | `feat(cpe): …` |
| 6 | The viewer's error state: a calm message, Try again, no clipped bar, "no image" thumbnails | DEV-8028 point 4 | `fix(cpe): …` |

DEV-8028 point 5 (404s without `Cache-Control`) is out of scope; it ships with DEV-8027.

**Shipping:** one draft pull request in dsp-repository, one commit per phase. Every phase is the `cpe` component
(`ARCH-MAP.md`: `cpe-core`, `cpe-store`, `cpe-components`, `cpe-web`, `cpe-image-viewer`, `public/cpe.js` and the
CPE docs all take the `cpe` scope), so "one commit per scope per slice" gives exactly one commit per phase. The
repository rebase-merges, so the six commits land on `main` as written. The PR body ticks `allow-many-commits`.
This plan file lands in the PR as well, as a `docs(docs):` commit at the bottom of the branch (seven commits in all;
`docs/specs/README.md`). Not a stack: the phases are small, share one reviewer, and
none needs to merge ahead of another.

The design proposals are the canvas https://claude.ai/artifact/RZCcH9pVCFmxDwsuAuPfKm (artboards Rail, Title,
Keys, Viewer). The local Alice stand-in (`bash .claude/tmp/run-alice.sh`, serving
`http://127.0.0.1:4102/cpe/alice-in-daschland/` and `/cpe/incunabula/`) is the visual reference; it is not in
the repository.

## Problem Statement / Motivation

Seen on Alice (0854), loaded locally on 2026-11-22, and in the hardening stack's review:

- **Rail (point 1).** At ≤860 px the rail stacks, and `record.css`'s `order: 1` puts the contents list after the
  whole chapter: about 15,900 px down at 320 px. The DOM order (rail first) also differs from the visual order
  (WCAG 1.3.2 / 2.4.3, noted in the comment at `record.css:697-706`).
- **Title (point 2).** `.editorial h1` is a fixed 60 px (`--size-8`) and `grid.css:81` sets `hyphens: manual`,
  so at 320 px `overflow-wrap` breaks "Wonderla|nd" and "DaSCHla|nd" with no hyphen.
- **Arrow keys (point 3).** The pages layout turns pages with Left/Right (`cpe.pageKey`); the contents layout
  does nothing, and a test pins that it has no keydown.
- **Viewer error (point 4).** On failure the `<image-viewer>` shows a red shadow-DOM error, CPE unhides
  `span.rv__err` inside the bar, the bar wraps and `.rv-unit { overflow: hidden }` clips the controls, which stay
  enabled and do nothing.
- **DEV-8085.** An incoming-links row whose source is a compound member links to the parent's detail page with
  `?page=<id>` (`LinkResolver::member_href`). If that page has no `compound-viewer source="$id"`, `?page=` is
  ignored without a message. Nothing checks it.
- **DEV-8086.** `docs/src/cpe/config-language.md:2987-2990` says a `style.css` override "is possible but deferred",
  which is not the decision.

## Proposed Solution

### Phase 1 — DEV-8085: `IncomingLinksParentWithoutReader` (warning)

A new data-dependent check in `cpe-core`'s `validate_with_data` (`core/src/validate.rs:362`), run in both arms:
`check_incoming_links_reader_data` in the success arm (beside `check_incoming_links_data`, :391) and
`check_incoming_links_reader_data_into_raw` in the raw arm (:445-466, same position in the order; the comment at
:452-456 says why the order matters).

For every page with a `resource-detail` carrying `incoming-links` (`Component::ResourceDetail { incoming_links:
Some(spec) }`, `ir.rs:1319`; `IncomingLinksSpec.class` is the source class, `ir.rs:970`):

0. If `spec.class` has a detail binding of its own, skip: `incoming_row_href`
   (`components/src/component/resource_detail.rs:903-908`) links a row to its own detail page first and uses
   `member_href` only when that is `None`.
1. Ask the data for the classes of the compound parents that have a member of class `spec.class`
   (new fact, below). None → no warning: the rows are never compound members.
2. For each parent class `P`, find the page bound to it (`build_class_routes` / `page_class_binding`,
   `validate.rs:5068`, :5202). None → no warning: `member_href` returns `None` and the row links elsewhere.
3. If that page's flat `body` has no `Component::CompoundViewer` whose `source` is the route's parameter
   (`$id` for `:id`, `$slug` for `:slug`; a literal `source` is not the parent's reader), push
   `DiagnosticKind::IncomingLinksParentWithoutReader { route, source_class, parent_class, parent_route }` with
   `Severity::Warning`. One diagnostic per (incoming-links page, parent class) pair. The test is against the route
   parameter, not `pairs_with_navigator` (`validate.rs:4595`): that predicate compares with the `resource-detail`'s
   `id` and never pairs an absent one, while `page_class_binding` also binds a page whose `resource-detail` has no
   `id`.

The raw arm reads the same from `RawConfig`: `resource-detail` nodes' `incoming-links` child `class` (as
`check_incoming_links_data_into_raw`, :810, does), and the bindings from raw pages' `route`, their
`resource-detail` `class` attribute and their `compound-viewer` `source` attribute. If no raw helper for the
class→route binding exists (none does today; `page_class_binding` and `build_class_routes` take typed `Page`s), add
one beside the raw sibling, mirroring `page_class_binding` (`validate.rs:5068-5086`): `raw_page.route` has exactly
one `:`-prefixed segment; the first `resource-detail` node whose `class` attribute is set, skipped when its `id`
attribute is a literal (set and not starting with `$`). Where two raw pages bind one class, take the first, as
`build_class_routes` (:5208) does; the success arm cannot meet that case (`AmbiguousClassRoute`, `check_class_routes`
:5104).

New fact on `ProjectFacts` (`core/src/validate/facts.rs:35-78`, dyn-compatible; `LiveProjectFacts` is its only
implementation, so no test fake needs the method):
`fn compound_parent_classes_of(&self, member_class: &str) -> Result<Vec<String>, FactsError>`, implemented in
`LiveProjectFacts` (`store/src/query.rs:99`, forwarding beside :132-134) by a query beside `compound_member_classes`
(:1265). It picks a member's parent the way the row query does (one parent per member, the lowest `parent_id`;
`query.rs:1516-1518`, `ORDER BY parent_id LIMIT 1`; `parent_id` is `TEXT` with binary collation, so `MIN` picks the
same one; the row query filters sources by exact class, `query.rs:1524`), so it never reports a parent other than the
one the rows would pick for that member. It looks at every member of the class, not only those that link to the
target, so it can warn for a class whose members never appear in a row; accepted (a warning, and the configuration is
still one a later data change would break):
`SELECT DISTINCT rp.class FROM (SELECT child_id, MIN(parent_id) AS parent_id FROM compound_parts GROUP BY child_id)
pp JOIN resources rc ON rc.id = pp.child_id JOIN resources rp ON rp.id = pp.parent_id WHERE rc.class = ? ORDER BY
rp.class` (schema checked: `store/schema.sql:94-99`; the `GROUP BY child_id` form has precedent at
`query.rs:1769`). A query error is `push_internal_query_error(report, "compound parents", …)`
(`core/src/validate/facts.rs:83`), as the other checks do.

The warning reaches `Project::warnings()`, is logged at activation (`server/src/activation.rs:563-576`) and
printed by `just validate-cpe` (`areas/access/server/src/validate.rs:81-87`) with no further change.

`partner_href` and `reader_entry_href` (`components/src/component/links.rs:97`, :112) also go through
`member_href`, but they are reached from other components with their own class bindings; this plan leaves them
unchecked (decision D3).

### Phase 2 — DEV-8086: docs only

Replace the bullet at `docs/src/cpe/config-language.md:2987-2990` ("Per-page CSS … a `style.css` override is
possible but deferred (DEV-8086)") with: all CSS comes from the token-CSS system; `theme {}` is the only way to
theme a project; a per-project stylesheet is not supported yet; it needs first a documented, stable set of public
tokens and selectors (CPE's classes are internal), delivery through the VRE bridge (which does not ship `assets/`),
cache headers and a boot check; tracked in DEV-8187. No other page under `docs/src/cpe/` makes the claim
(searched 2026-12-04; `page.rs:4445`'s "per-project stylesheet" is `incunabula.css`, the engine's own sheet).

### Phase 3 — title

- `editorial.css:12-17`: `.editorial h1 { font-size: clamp(2.25rem, 10vw, 3.75rem); … }` (36 px at 320,
  60 px from 600). Not a media query, so `component-library.md:63` ("a constrained dimension never grows in a
  narrower media query") is kept.
- `grid.css:81`: `.editorial h1 { hyphens: manual; }` becomes `hyphens: auto`. `<html lang>` is set per request
  (`web/src/page.rs:532`, :743), so the browser has the language.
- `.cv-member__title` (`record.css:744`, 42 px) and `.cv-compound-head__title` (:955, 42 px): add `hyphens: auto`
  only; at 42 px a ten-letter word fits the ~288 px measure.
- `.record__title` (`record.css:21`, 60 px): 42 px only inside `.record--reader` (`@container book (max-width:
  35.99rem)`, :834-838; container at :778). A plain record head (`resource_detail.rs:510`, e.g. an Alice character
  page) stays 60 px at 320 px, so it gets the same `font-size: clamp(2.25rem, 10vw, 3.75rem)` and `hyphens: auto`;
  the reader's container rule stays (decision D6).
- The header brand (19 px) stays.

### Phase 4 — rail disclosure

Markup (`render_compound_viewer`, `components/src/component/compound_viewer.rs:387`; pages layout :698-708,
contents layout :756-771), for `index="rail"` in both layouts:

```
div.cv-toc
  details.cv-toc__disclosure            ← new; no `open` attribute; holds the summary only
    summary.cv-index__cap.cv-toc__toggle
      "Contents · 13 parts"  span.cv-toc__now { "03 " (title) }
  nav.cv-toc__contents aria-label=…     ← unchanged, still the grid item: p.cv-toc__cap + ol.cv-toc__list
  div.cv-toc__reader
```

The list exists once, outside the `details`, as the disclosure's next sibling (decision D1). The summary text is
`compound_contents_cap(total, lang)` (`chrome.rs:2490`; in scope as `contents_cap` at `compound_viewer.rs:598`)
plus the current entry's number and name: `ordinal` and `m.name` exist only inside the `list_markup` closure
(:610-641), so the summary takes `page.index` (formatted `{:02}`) and
`page.members.get((page.index as usize).saturating_sub(1)).map(|m| &m.name)`; no new string. The summary text wraps at
320 px; it is not truncated.

CSS (`record.css` rail block, :662-741; the sibling selector works in every engine, no `::details-content`):

- Base rule `.cv-toc__disclosure { display: none }`, shown (`display: block`) inside the existing
  `@media (max-width: 860px)` block; no new `>860px` query. Above 860 px nothing else changes:
  `nav.cv-toc__contents` stays the grid item with its `position: sticky` (:711), and the rail looks and behaves as
  today.
- `≤ 860px`: drop `order: 1` (:709) and the rail's top margin; the disclosure comes first, above the list and the
  reader, closed. The gap to the reader goes on `.cv-toc__reader { margin-top: var(--space-4) }` (flex margins do
  not collapse), so it holds whether the list is shown or not. `.cv-toc__disclosure:not([open]) +
  .cv-toc__contents { display: none }` hides the list, out of the tab order and the accessibility tree, until the
  summary opens the disclosure; `.cv-toc__cap` is hidden (the summary carries it). Open, the list shows below the
  summary with the current entry marked. The list's `max-height` scroll stays, and so does `.cv-toc__contents`'
  `position: static; align-self: stretch` (:712).
- Rewrite the comment at :697-706: DOM order and visual order now agree.

A chapter turn swaps the reader fragment; the morph brings the `details` back without `open`, so the narrow rail
closes after a chapter is chosen from it (CPE's rule that a swapped region derives its state from the data;
`areas/access/cpe/CLAUDE.md`). That is the intended behaviour: the visitor lands on the new chapter, not on an
open list.

`pageKey` (`public/cpe.js:148-170`) ignores keys whose target is inside any `details` (:161-163). That exclusion
exists for the page picker (`details.pk`, `compound_viewer.rs:975`), but the collapsed index is a `details` too
(`details.cv-index`), and so are the rail's summary and the pages head's `details.cv-aside__more` (:1253), so
arrows stop while an index link has focus. Phase 4 narrows it to `.pk` and adds `//   .pk` to the header selector
list (`cpe.js:12-26`; the `details` line stays: `pickerTarget`, :134, still reads it). Arrows on the rail summary,
an index link or the `cv-aside__more` summary then turn the page; accepted, none of them uses the arrows. The page
of `cpe_js_header_selectors_occur_in_a_reader_page` (`web/src/page.rs:10586`; helper `reader_page_for_cpe_js`,
:10465) has a picker and index `Off`, so `.pk` is in it and no rail-only selector is added (decision D8).

### Phase 5 — arrow keys and keycaps

- `render_cv_root` (`compound_viewer.rs:322-359`): its `Some(keys)` arm is the pages variant (class
  `compound-viewer--pages`, `aria-labelledby`, the `data-class` binding), and the contents layout calls it with
  `None` (:563, :753, :771). Split the keydown from the pages variant (a separate `keys: Option<&str>` parameter, or
  equivalent), so the contents article gets `data-on:keydown="cpe.pageKey(evt, el)"` (`PAGES_KEYS_EXPR`, :1104)
  after its `data-init` and keeps its class and attributes: `<article class="compound-viewer page"
  id="compound-viewer" tabindex="-1" data-on:popstate__window=… data-init=… data-on:keydown=…>`. The tests that pin
  the plain root's start (:2845, :2861) keep passing.
- `render_compound_pager` (:1466-1489): the step links get `rel="prev"` / `rel="next"` and
  `aria-keyshortcuts="ArrowLeft"` / `"ArrowRight"`, and a decorative keycap after the arrow:
  `kbd.pg__key aria-hidden="true" { "←" }`. An inert end is a `span` (`aria-disabled`) and gets neither.
- A compact pager in the contents chapter head, after the eyebrow: `div.pg.pg--head` with the same two links as
  `render_compound_pager` (same `href`, `data-on:click__prevent` `@get`, `aria-label`, visible arrows) minus
  `rel`, plus `aria-keyshortcuts` and keycaps, around a plain `span.pg__count` "02 / 13" (zero-padded `{:02} /
  {:02}`, as the brief shows; not the main pager's unpadded `count_text`, :594). No `rel`, no `nav`
  landmark, no `aria-live` (decision D4), so the article keeps one `a[rel=prev]` and one `a[rel=next]`, and
  `pageKey`'s first match is the main pager's. `head_markup` is built at :491, before the `total == 1` return
  (:563) and before the step values exist (`prev_href`, `prev_get`, `next_get`, `count_text`, the labels: :567-594),
  and it is a finished `header.cv-member__head` (eyebrow, then `h2`). So the contents head becomes a function (or
  closure) taking an optional pager, called once the step values exist and placed into the contents branches (rail
  :757, collapsed :741, off); it puts the pager between the eyebrow and the `h2`. A one-member compound (:563)
  calls it without a pager (no "01 / 01") and keeps its plain article with no keydown; rendered for every `index`
  value (rail, collapsed, off). The head pager's links share their names
  with the main pager's (two "Next" links to one target); accepted, D11.
- The pages layout's `render_reader_pager` (:1380-1451) gets the same `aria-keyshortcuts` and keycaps
  (decision D5).
- CSS (`media.css` beside `.pg`, :63-97): `.pg__key` is `visibility: hidden` by default (its space reserved); shown under
  `@media (pointer: fine)` when `.compound-viewer:focus-within`. A small bordered mono keycap from the existing
  tokens; no new token.
- `pageKey` itself needs no change here: Phase 4 already narrowed its exclusion to the picker.
- Every snapshot holding a pager changes: the contents ones and the pages-layout ones with `nav.pg--reader`
  (`pages_off`, `pages_collapsed`, `pages_non_iiif`, `pages_stale_address`, `pages_picker_*`, `reader_pager_*`,
  `picker_marks_annotated_pages`), plus `cpe-web` page snapshots that embed a reader.

### Phase 6 — viewer error state

In the `image-viewer` crate (`image-viewer/assets/image-viewer.js`):

- **Paging after a failure.** OSD's `open()` closes the world first, so after a failed open `isOpen()` is false and
  `goToPage(n)` (:843) only queues `_pendingPage`: `_tryApplyPendingPage` (:853-861) returns at :854 and no `open`
  follows. Paging from a failed image to a good one therefore stays on the error today. Fix: `_fail` sets
  `this._failed = true`; `_initOsd` and `_onOpen` clear it; `_tryApplyPendingPage` proceeds when
  `this._viewer.isOpen() || this._failed` (the page-equals-current check at :859 still makes paging to the failed
  page itself a no-op).
- A public `retry()` method: hides `_error`; sets `_pendingPage = this._viewer.currentPage() + 1` only when
  `_pendingPage == null` and a viewer exists (OSD's `goToPage` sets the sequence index before opening, so after a
  failed turn `currentPage()` is the failed page, 0-based; a page queued by `goToPage` before the first open failed
  is kept); then `_scheduleInit()` (`_initOsd` calls `_teardown()` itself, :1194, and bumps `_gen`). It leaves the
  stage hidden (`_onOpen` unhides it and resizes, :628-629). Without `_pendingPage`, `_initOsd` reopens the `page`
  attribute's image (:1233), not the failed one. A new failure calls `_fail` again.
- A `viewer-opened` event (bubbling, no detail) dispatched from `_onOpen` (:628; wired at :1293), which already
  clears the crate's own error (:638); it fires on every successful open, a sequence page turn included, and is the
  success signal the host needs (today only `viewer-rendered` exists, which fires per render).
- `_fail(detail)`: dispatches a new detail object `{ message, status }` instead of OSD's event (`message` as today;
  `detail` may be OSD's event, an `Error` or a string). `status` is a number when the message carries an HTTP status
  (OSD's text is `HTTP <status> attempting to load TileSource: <url>`; `/HTTP ([1-9]\d{2})/`); otherwise absent
  (a blocked or aborted request gives `HTTP 0`). The crate's own `.error` stays for other hosts.
- `_fail` also marks the host: attribute `data-iv-error` (and the status, if any, as `data-iv-error-status`), removed
  in `_onOpen` and, with `_failed`, at the top of `_initOsd` (beside `_teardown`, :1194), so a rebuild after a
  changed `tile-sources` starts clean. Neither is an observed attribute (:399-410), so setting them does not rebuild
  the viewer. A host whose listener was not yet bound when the error fired reads the state from them (below).
- `loadOpenSeadragon()` (:140-155) caches its promise, a rejected one too, so a retry after the OSD script failed to
  load would fail at once. On that rejection it clears the cached promise and removes the script element, so
  `retry()` loads it again.
- Only an open failure reaches `_fail`; a single tile that fails leaves a blank area (no `tile-load-failed`
  handler). One sentence in the crate's doc says so.

In CPE (`components/src/component/media.rs`, `components/style/media.css`):

- A stage message, a sibling of `image-viewer` inside `.rv__canvas`: an icon (aria-hidden, an existing `svg.ico`
  glyph), the visible text "This image couldn't be loaded." (`ChromeMsg::RvViewerErrorLabel`, reworded in four
  languages), a mono detail line `HTTP 404` filled from `$viewerErrorStatus` (shown only when non-zero), and a text
  button "Try again" (`ChromeMsg::RvViewerRetry`, new). The wrapper carries a static `hidden` plus
  `data-attr="{'hidden': !$viewerError}"` (as `span.rv__err` does today, `media.rs:1261`), paired with a `[hidden]`
  rule, so nothing shows before hydration or without script. A compact layout keeps the button inside the canvas
  when the canvas is short (320 px): the icon is dropped below a height (container query or `max-height` media
  query), the text and button stay. `image-viewer::part(error) { display: none }` hides the crate's red error (and
  its `role="alert"`) inside CPE.
- The announcement: a `p[role=status]` that is always in the DOM (never `hidden`) and is a sibling of the hidden
  wrapper, not inside it (a live region inside a `hidden` ancestor announces nothing). It carries the visible message
  and detail text, written only while `$viewerError` through `data-text` (`$viewerError ? '<message>' + … : ''`),
  with `:empty { display: none }`; the wrapper holds the icon, the frame and the button. The message literal in the
  expression is built with `escape_js_string_literal` (`core/src/util.rs:452`, used at `media.rs:804`; it escapes every character outside `[A-Za-z0-9_-]` as `\uXXXX`, so the test asserts the decoded message, not the literal): the texts hold apostrophes ("couldn't",
  "n'a pas"). Unhiding a live region is announced unreliably, a content change is not. The button sits outside it.
- Error before hydration: `.rv__canvas` gets `data-init` that seeds the same signals from the crate's host marks
  (`data-iv-error`, `data-iv-error-status`), through a `cpe.js` function that takes `el` and returns the status (or
  `-1` for "no error"), e.g. `const s = cpe.viewerFailedStatus(el); if (s >= 0) { $viewerError = true;
  $viewerErrorStatus = s }`. Without it, an open that fails before DataStar binds `data-on:viewer-error` would leave
  a blank stage now that the crate's own error is hidden. If DataStar does not load at all, nothing of the viewer's
  chrome works and no message shows; accepted.
- `VIEWER_ERROR_EXPR` (:561, used at :694 and :724) becomes `$viewerError = true; $viewerErrorStatus =
  cpe.viewerErrorStatus(evt); $expand = false; $rail = 'closed'`: the bar's WIDER and Details toggles are among the
  hidden controls (`#…-wider-toggle` is inside `div.rv__ctrls`, :1266, :1326-1334), and a visitor left in the
  expanded state would have the record head and body `inert` (`HIDDEN_WHEN_WIDE_ATTR`, :153-154) with no way back.
  `cpe.viewerErrorStatus` returns `Number.isInteger(evt?.detail?.status) ? evt.detail.status : 0`. Only a number
  reaches a signal (the existing "no echo of `evt.detail`" stance stays). `CANVAS_SIGNALS_DEFAULT` (:346-347) gains
  `viewerErrorStatus: 0`, which also covers the `_compound` swap reset (`viewer_reset_signals_json`, :378). Signal
  names checked: `$expand`, `$rail` (`closed|adjust|details`, :47; declared at :246 and in `RV_SIGNALS_RESET`, :357).
- A new `data-on:viewer-opened` on `.rv__canvas` beside `data-on:viewer-error`: `$viewerError = false;
  $viewerErrorStatus = 0`. It clears the state after Try again and after paging a sequence from a failed image to a
  good one (`goToPage` opens it without a retry, once the crate's paging fix above is in).
- Try again: `data-on:click="cpe.viewerRetry(el); $viewerError = false; $viewerErrorStatus = 0"`.
  `cpe.viewerRetry` finds the unit's `image-viewer`, calls `retry()`, and moves focus to `.rv__canvas` (which gets
  `tabindex="-1"`; `focus({ preventScroll: true })`) before the button hides, so focus is not lost. Clearing the
  signals on click empties the status region, so a repeated failure fills it again and is announced again; while
  the retry loads, the controls show as for any loading image. The canvas follows the `.pk__head` focus pattern
  (`record.css:1075-1076`): `.rv__canvas:focus { outline: none }` and a `:focus-visible` ring.
- `media.rs`'s doc comment at :549-561 ("a quiet mono line in the bar, not a dialog") is rewritten for the stage
  message; its "no `data-show`, static `hidden` plus `data-attr`" and "no echo of `evt.detail`" rules stay.
- `$viewerError` stays page-wide: a page cannot render two viewers (`MultipleImageViewers`, `validate.rs:4512-4528`,
  an Error; the pages reader mounts one unit, `compound_viewer.rs:1340`), and a member swap resets the signals. The
  doc comment says so.
- The bar: `span.rv__err` leaves the bar (the stage message replaces it). `div.rv__ctrls` gets
  `data-attr="{'hidden': $viewerError}"` and a `.rv__ctrls[hidden] { display: none }` rule, so the controls are
  hidden and out of the tab order; `.rv__bar`'s `min-height: var(--bar-h)` keeps the height. The image pager,
  caption and thumbnails are outside `.rv__ctrls` and stay.
- The clip: `.rv` has a fixed `height` and the rows `auto minmax(12rem, 1fr) auto` (`media.css:473`), `.rv-col` a
  fixed height on desktop (:308-311), and `.rv-unit` clips (`overflow: hidden`, :432). The 12rem floor on the canvas
  row is what pushes a wrapped bar out of the unit. Taking `.rv__err` out of the bar removes the measured wrap; for
  "never clipped" where the controls still wrap (320 px), lower the canvas row's floor (to `0`, or to the largest
  value at which the bar fits at 320 px) and rewrite the comment at :460-472, which defends the floor for the sticky
  column. The canvas may then shrink; the e2e cases below check that the bar stays inside the unit and that the
  canvas keeps a height above zero at 320 and 1280 px. `.rv__canvas` already clips its own content (:476). No
  `overflow`/`border-radius` on `.rv` is needed: `.rv-unit` already has both.
- Thumbnails (`a.em-thumb`, :1539-1553): the `img` gets the crop-error pair, as constants beside the expression
  (`components/src/component/project/incunabula/showcase.rs:45-51`): `data-on:error="el.closest('.em-thumb').classList.add('is-failed')"`
  and `data-init="el.complete && !el.naturalWidth && el.closest('.em-thumb').classList.add('is-failed')"`.
  `.em-thumb.is-failed` hides the `img` and shows a flat hatched tile (a `repeating-linear-gradient` of existing
  tokens) with a mono label "No image" (`ChromeMsg::ThumbNoImage`, new; `span.em-thumb__none aria-hidden="true"`).
  The link keeps its accessible name: it carries its own `aria-label` and the `img` has `alt=""` (`media.rs:1541`, :1550).
  The new inline expression is added to the exception list in `areas/access/cpe/CLAUDE.md` and
  `docs/src/cpe/component-library.md` *JavaScript*, beside the crop-error marks.

## Alternative Approaches Considered

- **Rail: a second, collapsed copy of the list shown only ≤860 px.** No browser-support question, but two lists
  in the DOM: two `aria-current` entries, two `nav` landmarks or a hidden one, and two places to change. The brief
  prefers no duplication. Rejected.
- **Rail: `<details open>` as the facet panel does.** Always works on desktop, but the narrow default is open,
  against the decision ("closed"). Rejected.
- **Rail: a script that closes the disclosure on narrow screens.** A flash of the open list and a JS
  dependency for layout. Rejected.
- **Rail: the list inside a closed `details`, forced visible on desktop with `::details-content {
  content-visibility: visible }` under `@supports selector(::details-content)`.** The first plan's choice. Rejected
  in review: in an engine without `::details-content` (Chrome < 131, Safari < 18.4, Firefox < 143; caniuse, ~90 %
  global support in 2026) the desktop rail would sit behind a closed summary, against "desktop rail unchanged"; and a
  closed `details` forced visible is still exposed as collapsed to assistive technology (CSSWG issue, 2025-11),
  with its summary hidden. The DPE facet plan (`docs/specs/2026-11-25-dpe-facets-crawler-trap/`) rejected the same
  technique for the first reason. The sibling list (D1) needs neither.
- **Keys: `rel` on both the head pager and the main pager.** Both point at the same chapter, so `pageKey` would
  still work, but the article would have two `rel=next` links and the brief asks for one. Rejected.
- **Viewer: restyle the crate's shadow-DOM `.error` instead of a CPE message.** The strings must be CPE's
  `ChromeMsg` in four languages and the Try again button must call back into the page; the crate has neither.
  Rejected; the crate keeps its default for other hosts, CPE hides it with `::part(error)`.
- **Viewer retry by re-setting `tile-sources`.** Works today through `attributeChangedCallback`, but depends on
  the attribute value being re-set to itself firing a change and on CPE knowing which attribute to touch. A named
  `retry()` is the explicit API. Rejected.
- **Design system.** CPE's design system is its own component library (`components/`, `component-library.md`),
  not Mosaic. The rail reuses the existing `cv-index` summary styling; a `details` that holds only its summary and
  shows its next sibling through `:not([open]) +` is new in CPE. The keycap, the "no image" tile and the viewer's
  stage message with its always-present status region are new, small patterns within the existing tokens.
  `cpe.viewerRetry` calls a crate method on a DOM node and moves focus, and `cpe.viewerFailedStatus` reads host
  attributes: both stay DOM-level, so they fit `component-library.md`'s rule that a `cpe.js` function sees no
  signals; the signal writes stay in the attributes.

## Technical Considerations

- **Order of phases.** Phase 4 adds the rail's disclosure and narrows `pageKey`'s `details` exclusion in the same
  commit, so the collapsed index's links stop swallowing the arrow keys before Phase 5 binds the keys in the
  contents layout. Phases 1–3 are independent.
- **Snapshots.** Phase 4 changes the six rail snapshots (`snapshot_compound_viewer_first_member`, `_middle_member`,
  `_last_member`, `_member_with_media_scan`, `_member_declared_label_de`, `_pages_rail`); Phase 5 every snapshot
  holding a pager (Phase 5 lists them); Phase 6 the five `snapshot_render_media_viewer_*` and every snapshot
  embedding a viewer unit (the pages-layout ones too). Accept with
  `just snap-accept //areas/access/cpe/components:cpe_components_test` and review with `git diff`
  (`areas/access/cpe/CLAUDE.md`; learning `docs/learnings/test-setup/insta-snapshot-accept-by-rename-keeps-assertion-line.md`).
- **`rail-layout.spec.ts` reads the `pages_rail` snapshot** by path (`page.setContent`), so the Phase 4 markup
  reaches the layout spec automatically.
- **The e2e suite** is `areas/access/cpe/web-e2e-tests/` (all spec paths below are under it), projects
  `chromium-js` and `chromium-nojs` only (`playwright.config.ts:40-54`; no WebKit or Firefox). It serves Incunabula
  only, whose reader is `layout="pages" index="none"`. No served page has a contents layout or a rail, and no served
  record viewer has a sequence, an image pager or thumbnails (every Incunabula record has one image; the only
  `resource-detail media=` page is `/cpe/incunabula/strips/:id`).
  - CSS-only layout checks use the `page.setContent` pattern of `rail-layout.spec.ts` (decision D7).
  - Specs that need `cpe.js` and DataStar serve the snapshot markup from a same-origin URL instead: a
    `page.route(`${baseURL}/cpe/incunabula/_fixture-…`)` that fulfils the HTML, then `page.goto` it, with the
    stylesheets, `cpe.js` and `datastar.js` linked by relative URL; the fragment `@get`s are intercepted with
    `page.route`. A `setContent` page has an opaque origin, from which the module script and `@get`s would be
    cross-origin.
  - Specs import `test` from `./support/test`, whose `sameOriginOnly` fixture aborts every other origin, IIIF
    included. A per-test `page.route` overrides it: `route.fulfill({ status: 404 })` for a failure; for a success,
    fulfil `info.json` and the tiles with `Access-Control-Allow-Origin: *` (OSD loads `info.json` by XHR and tiles
    with `crossOrigin`).
  - Because of that fixture, every viewer in the existing specs already fails to open (aborted, `HTTP 0`, no
    status). After Phase 6 they all show the stage message with the controls hidden, the axe run included; no
    existing spec clicks `.rv__ctrls`.
- **`$viewerError` is a page-wide signal**, and stays one: a page cannot render two viewers (Phase 6).
- **No new file** in `components/style/` or `public/`, so `server/src/static_files.rs` needs no row.
- **No new `PreEscaped(`.** Keycaps and the icon are text or inline markup built with Maud.
- **ChromeMsg strings** (`components/src/chrome.rs`): `RvViewerErrorLabel` reworded; `RvViewerRetry` and
  `ThumbNoImage` new; fr/it are drafts as the existing doc comment says. None composes a class noun.
- **maudfmt** has no `--check` and skips `html!` nested in call arguments (learning
  `dasch-specs/learnings/best-practices/maudfmt-adoption-no-check-mode-and-clippy-gotchas.md`); `just check` is
  the gate.

### Accessibility

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|-----------------|-------------------------|---------------|---------------------|--------------|---------------|
| Rail disclosure ≤860 px | `cv-index` summary styling | Tab to summary, Enter/Space toggles; opened, the list's links follow in DOM order, before the reader; closed, they are `display: none` (out of the tab order) | summary text "Contents · 13 parts 03 Title"; native `details` expanded state on the summary; `nav` keeps its `aria-label`; current link `aria-current="page"` | closed by default and after a chapter turn | none (native) |
| Rail >860 px | existing rail | unchanged: the `details` is `display: none`, the `nav` is shown as today | unchanged | always shown | none |
| Contents pager + head pager | `.pg` pager | Tab through both; Left/Right anywhere in the article but inside inputs, the picker or the viewer | links named "Previous"/"Next" (existing labels, so label-in-name holds), `aria-keyshortcuts` (a hint; AT support is uneven); inert ends are `span[aria-disabled]` without `aria-keyshortcuts` | enabled / inert at the ends | main pager's count stays `aria-live="polite"`; head count not live |
| Keycaps | new `.pg__key` | not focusable | `aria-hidden="true"` | shown only with `:focus-within` and `pointer: fine`; space reserved (`visibility`), so the pager does not shift | none |
| Viewer error message | new stage message in `.rv__canvas` | Try again is a `button` outside the live region; on activation focus moves to the canvas (`tabindex="-1"`, `:focus-visible` ring) before the button hides | an always-present `p[role=status]`, sibling of the hidden wrapper, filled while `$viewerError`; button named "Try again" | shown while `$viewerError` (seeded by `data-init` when the error came before hydration); static `hidden` before hydration | the status's content change announces the message, on every failure |
| Viewer bar controls in error | `.rv__ctrls` | removed from tab order (`hidden`) | — | hidden, as the owner decided; zoom has no function without an image, and WIDER/Details are reset (`$expand = false`, rail closed) so no `inert` state is left without its toggle | none |
| "No image" thumbnail | new `.em-thumb.is-failed` | unchanged link | link keeps its `aria-label`; label aria-hidden | shown on `img` error, also before hydration | none |
| Contrast, reflow, target size | existing tokens | — | the "No image" label, the keycap border and the `HTTP 404` line meet 4.5:1 (text) / 3:1 (border) on their backgrounds; the stage message and the rail reflow at 320 px / 400 % zoom without horizontal scroll; Try again is at least 24 × 24 px | — | — |

## Implementation Phases

While iterating, `bazel test` on the packages a phase changes (`CLAUDE.md`); each phase's gate is `just test`
(the repository's declared test command; Bazel reruns only what changed). Each new or changed e2e spec is run once
in its own phase, filtered (`just test-e2e-cpe` with a Playwright filter, or `npx playwright test <spec>` in
`areas/access/cpe/web-e2e-tests/` against the running release build), so a failure is fixed in the phase that
caused it. The full `just test-e2e-cpe` and the visual check on Alice run once, in the final review after Phase 6.
A fix found in a phase review, or later, is amended into the commit of the phase that introduced the bug
(`git commit --amend` while it is the last commit; otherwise `git commit --fixup <sha>` then
`git -c sequence.editor=true rebase --autosquash --interactive <base>`, which opens no editor), never committed as a
separate `fix:` (`CLAUDE.md`).

#### Phase 1: DEV-8085 — warn when an incoming-links row's compound parent hosts no reader

- [x] Tests first: fixture `areas/access/cpe/web/tests/projects/broken-incoming-links-parent-without-reader/`
  (`config.kdl` + `data.sql`): a page with `resource-detail` + `incoming-links class=<member class>`, member
  resources in `compound_parts` under a parent class bound to a detail page with no `compound-viewer`
- [x] Fixture `broken-incoming-links-parent-without-reader-raw/`: the same, without the site title, so the raw arm runs
  (as `broken-empty-compound-source-raw/`)
- [x] Fixture `good-incoming-links-parent-with-reader/`: the parent's detail page has `compound-viewer source="$id"`
- [x] Tests in `areas/access/cpe/web/tests/validation.rs`, modelled on the EmptyCompoundSource tests (:1341-1480)
  and on the `broken-incoming-links-misses-host` / `-raw` fixtures: the broken fixture loads with warnings only; the
  warning has `Severity::Warning`, the new kind, and a message naming the member class, the parent class and the
  parent's route
- [x] Test: the raw fixture fails on `MissingSiteTitle` and still carries the new warning
- [x] Test: the good fixture has no such warning
- [x] Fixtures for the cases below, each a small `config.kdl` + `data.sql` beside the others (`good-…` where no
  warning is expected): `good-incoming-links-parent-unbound/` (parent class bound to no page),
  `good-incoming-links-member-has-own-page/` and its `-raw` twin (member class bound to a detail page of its own),
  `broken-incoming-links-two-parents/` (a member under two parents in `compound_parts`: the lower `parent_id`'s class
  has no reader, the higher one's has), `broken-incoming-links-parent-literal-source/` (the parent's page has a
  `compound-viewer` with a literal `source`)
- [x] Test: a parent class with no bound detail page gives no warning (the row links elsewhere)
- [x] Test: a member class with a detail page of its own gives no warning (the row links to that page first,
  `incoming_row_href`), in both arms
- [x] Test: a member of two parents is checked against the parent the rows link to (the lowest `parent_id`) only:
  the two-parents fixture warns, naming the lower parent's class
- [x] Test: a parent page whose `compound-viewer` has a literal `source` warns
- [x] Store test in `store/src/query.rs` beside `compound_member_classes_literal_parent_and_all_parents` (:4759):
  `compound_parent_classes_of` returns the classes of the parents the rows pick (one per member, the lowest
  `parent_id`) and nothing for a class that is no member
- [x] `ProjectFacts::compound_parent_classes_of` in `core/src/validate/facts.rs`
- [x] The query and its `LiveProjectFacts` forwarding in `store/src/query.rs`
- [x] `DiagnosticKind::IncomingLinksParentWithoutReader` with a `///` doc in `core/src/diagnostic.rs`, its arm in
  `fn severity`'s Warning group (:1218-1236), and an entry in the severity test's incoming-links list (~:1666-1680,
  after `IncomingLinksPropertyMissesHost`)
- [x] `check_incoming_links_reader_data` in the success arm of `validate_with_data`
- [x] `check_incoming_links_reader_data_into_raw` in the raw arm, at the same position in the order
- [x] Doc comment of `LinkResolver::member_href` (`components/src/component/links.rs:70-81`): the pairing is now
  checked at activation, as a warning
- [x] `docs/src/cpe/config-language.md:1582-1585`: replace "is not itself validated (DEV-8085)" with a sentence
  naming the warning
- [x] `docs/src/cpe/config-language.md` validation surface (~2546+): a bullet in the list's form ("… produces
  `IncomingLinksParentWithoutReader` (**warning**, data-dependent, both arms — …)")
- [x] `just test` passes
- [x] `just validate-cpe` passes with no new warning: Incunabula's one `incoming-links` (`class="Page"`,
  `areas/deposit/vre-bridge/inputs/0803/config.kdl:814`) has `Book` parents, whose `/books/:id` page has
  `compound-viewer source="$id"` (:588). A new warning there means the check is wrong
- [x] One commit `feat(cpe): warn when an incoming-links row's compound parent hosts no reader (DEV-8085)`
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: DEV-8086 — the docs state that a per-project stylesheet is not supported yet

- [x] Replace the "Per-page CSS" bullet at `docs/src/cpe/config-language.md:2987-2990` with the decision: `theme {}`
  is the only way to theme a project; a per-project stylesheet is not supported yet; the four prerequisites; DEV-8187
- [x] Grep `docs/src/cpe/` and `areas/access/cpe/` once more for "style.css" / "deferred" claims; none other is expected
- [x] `just check` passes (mdBook links)
- [x] One commit `docs(cpe): say a per-project stylesheet is not supported yet (DEV-8086)`
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: the page title has a fluid size and hyphenates

- [x] Test first (e2e, `areas/access/cpe/web-e2e-tests/tests/rail-layout.spec.ts` or a new `title.spec.ts` on the
  same `setContent` page): at 320 px an `.editorial h1` "Alice's Adventures in Wonderland" has a computed `font-size` of about 36 px and
  computed `hyphens: auto`, no word's rect is wider than the heading's column, and the page does not scroll sideways;
  at 1280 px the size is 60 px. Catches a return to the fixed 60 px or to `hyphens: manual` (whether a break carries a
  hyphen cannot be read from script, and headless Chromium may lack dictionaries; the final visual check covers it)
- [x] `.editorial h1` font-size `clamp(2.25rem, 10vw, 3.75rem)` in `components/style/editorial.css`
- [x] `grid.css:81`: `hyphens: auto`
- [x] `hyphens: auto` on `.record__title`, `.cv-member__title`, `.cv-compound-head__title` (`record.css`), and
  `.record__title`'s base `font-size` `clamp(2.25rem, 10vw, 3.75rem)` (the `@container book` rule at :834-838 stays)
- [x] e2e case on the same page: a plain `.record__title` (not inside `.record--reader`) is about 36 px at 320 px
- [x] `just test` passes
- [x] `just lint-e2e` passes
- [x] The new e2e case passes (filtered run)
- [x] One commit `fix(cpe): give the page title a fluid size and let it hyphenate (DEV-8028)`
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: on narrow screens the contents rail is a closed disclosure above the reader

- [x] Tests first (`compound_viewer.rs` tests): for `index="rail"` in the contents and in the pages layout, the rail
  holds `details.cv-toc__disclosure` without `open`, containing only its `summary`, which holds "Contents · N parts"
  and the current entry's `{ordinal:02}` and name; `nav.cv-toc__contents` follows the `details` as its next sibling;
  the markup holds exactly one `ol.cv-toc__list` and one `aria-current`
- [x] Update `index_rail_is_the_two_column_toc` (:2836), which asserts no `cv-index` in the rail (the summary now
  carries `cv-index__cap`), to the new markup
- [x] Keep `snapshot_compound_viewer_pages_rail`'s test (:3078) asserting the rail precedes `div.cv-toc__reader`
- [x] Markup change in `render_compound_viewer`, both layouts
- [x] `record.css`: base `.cv-toc__disclosure { display: none }`, shown at ≤860 px; there drop `order: 1` (:709)
  and the top margin, add `.cv-toc__reader { margin-top: var(--space-4) }`,
  `.cv-toc__disclosure:not([open]) + .cv-toc__contents { display: none }`,
  `.cv-toc__cap` hidden; the desktop rules of `.cv-toc__contents` (grid item, sticky, :711) unchanged
- [x] Rewrite the WCAG comment at `record.css:697-706`
- [x] `cpe.js` `pageKey`: the exclusion `details` → `.pk` (the picker), so collapsed-index links no longer stop the
  arrow keys; `//   .pk` in the header selector list (`cpe.js:12-26`; the `details` line stays for `pickerTarget`)
- [x] Test (`web/src/page.rs:10586`): `cpe_js_header_selectors_occur_in_a_reader_page` still passes with `.pk` listed
- [x] `just snap-accept //areas/access/cpe/components:cpe_components_test`; review the six rail snapshots with `git diff`
- [x] `rail-layout.spec.ts`: an order case — at ≤860 px the disclosure's top is above `.cv-toc__reader`'s and below
  the viewport's height at 320 px (within the first screen), and the list is not visible until the summary is
  clicked; opened, the list is visible above the reader; at >860 px the summary is not visible, the rail is beside
  the reader (rail's right ≤ reader's left) and the list is visible; the existing four checks still hold at all
  eight widths
- [x] `rail-layout.spec.ts`: at 320 px, with the disclosure closed, the list's links are not reachable by Tab; opened,
  they are, before the reader's (`chromium-js`)
- [x] Doc comments in `compound_viewer.rs` that describe the rail (:8-12, :77-78, :381-383)
- [x] `docs/src/cpe/component-library.md:66-69`: the rail at ≤860 px is a closed disclosure above the reader
- [x] `just test` passes
- [x] `just lint-e2e` passes
- [x] `rail-layout.spec.ts` passes (filtered run)
- [x] One commit `fix(cpe): show the contents rail as a closed disclosure above the reader on narrow screens (DEV-8028)`
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 5: Left/Right turn chapters in the contents layout, with a keycap cue

- [x] Tests first: reverse `pages_root_binds_the_arrow_keys_to_cpe_page_key`'s contents assertion (:3012) — the
  contents root carries `data-on:keydown="cpe.pageKey(evt, el)"` and keeps `class="compound-viewer page"`, no
  `compound-viewer--pages`, no `aria-labelledby` (the start pinned at :2845 and :2861 still holds)
- [x] Test: the contents pager's step links carry `rel="prev"`/`rel="next"` and `aria-keyshortcuts`; an inert end
  (`span`) carries neither; the article holds exactly one `a[rel=prev]` and one `a[rel=next]`
- [x] Test: the head pager shows "02 / 13" between two links with the main pager's `href` and `@get` and
  `aria-keyshortcuts`, has no `rel`, no `nav` and no `aria-live`; inert ends at the first and last chapter; absent for
  a one-member compound; present with index rail, collapsed and off
- [x] Test: keycaps are `aria-hidden` in both pagers and in the pages layout's reader pager
- [x] Update `contents_pager_is_unchanged` (:4056-4071) and `pages_pager_steps_carry_words_names_and_rel` (:3997)
- [x] Markup: `render_cv_root`'s keydown split from the pages variant; `rel` + `aria-keyshortcuts` + keycaps on
  `render_compound_pager`; the contents head built (as a function taking an optional pager) after the step values (:567-594), the pager between eyebrow and `h2`, placed in the contents
  branches; `aria-keyshortcuts` + keycaps on `render_reader_pager`
- [x] `media.css`: `.pg--head` and `.pg__key`, shown (`visibility`, space reserved) under `@media (pointer: fine)`
  with `.compound-viewer:focus-within`
- [x] `just snap-accept //areas/access/cpe/components:cpe_components_test`, and the `cpe-web` target if its page
  snapshots embed a reader; review every pager snapshot with `git diff`
- [x] e2e spec (new `contents-keys.spec.ts`, markup served same-origin as *Technical Considerations* describes, with
  `cpe.js` and `datastar.js`; the collapsed-index markup is built in the spec or taken from a new snapshot test, no
  committed snapshot has it): on a middle-chapter contents snapshot, with focus in the reader, ArrowRight issues the
  next chapter's `_compound` request and ArrowLeft the previous one (routes intercepted); Shift+Arrow turns nothing;
  an arrow in an `input` or on the picker's summary (`details.pk`, pages layout) turns nothing; an arrow on a link of
  the opened rail disclosure at 320 px and on a link of the collapsed index turns the chapter; a click on the head
  pager's Next issues the same request as the main pager's; on the `pages_rail` snapshot, an arrow with focus on a
  rail link turns the page; in `chromium-nojs` the spec fails if its precondition is missing rather than skipping
  silently, and the key cases are skipped there by an explicit project check
- [x] e2e case: keycaps are visible with focus in the reader and hidden without it, in both layouts (`chromium-js`,
  `pointer: fine`)
- [x] `docs/src/cpe/component-library.md` *JavaScript* (:78-96): `pageKey` serves both layouts; keycaps and
  `aria-keyshortcuts`
- [x] `just test` passes (incl. `cpe_js_header_selectors_occur_in_a_reader_page`)
- [x] `just lint-e2e` passes
- [x] `contents-keys.spec.ts` and `book.spec.ts` pass (filtered run)
- [x] One commit `feat(cpe): turn chapters with the arrow keys in the contents layout (DEV-8028)`
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 6: the viewer's error state

- [x] Tests first (`media.rs` tests, :2115-2186): the stage message is in `.rv__canvas` with a static `hidden` and
  `data-attr="{'hidden': !$viewerError}"`, the icon, the status line and a Try again `button`
- [x] Test: an always-present `p[role=status]` (no `hidden`, not inside the hidden wrapper) has a `data-text` that
  yields the message only while `$viewerError`, its literal escaped (an apostrophe in the text survives); the Try
  again button is outside it
- [x] Test: `.rv__ctrls` carries `data-attr="{'hidden': $viewerError}"`; `span.rv__err` is no longer in the bar
- [x] Test: `data-on:viewer-error` sets `$viewerError`, `$viewerErrorStatus` through `cpe.viewerErrorStatus(evt)`, and
  resets `$expand` and `$rail`; `CANVAS_SIGNALS_DEFAULT` declares `viewerErrorStatus: 0`
- [x] Test: `data-on:viewer-opened` on the canvas clears `$viewerError` and `$viewerErrorStatus`; `.rv__canvas` has
  `tabindex="-1"` and the `data-init` that seeds the signals from the host marks
- [x] Test: the Try again button's click calls `cpe.viewerRetry(el)` and then clears both signals
- [x] Test: a thumbnail `img` carries the `data-on:error` and `data-init` marks
- [x] Test (`chrome.rs`): `RvViewerErrorLabel` (reworded), `RvViewerRetry` and `ThumbNoImage` have text in
  en/de/fr/it
- [x] `image-viewer.js`: `_failed` flag and `_tryApplyPendingPage` proceeding after a failure (paging from a failed
  image reopens)
- [x] `image-viewer.js`: public `retry()` (keeps a queued `_pendingPage`, else the failed page; stage left hidden)
- [x] `image-viewer.js`: `viewer-opened` from `_onOpen`; `data-iv-error` / `data-iv-error-status` set in `_fail`,
  removed in `_onOpen` and at the top of `_initOsd` (with `_failed`)
- [x] `image-viewer.js`: `loadOpenSeadragon()` drops a rejected cached promise and its script element
- [x] `image-viewer.js`: `viewer-error` detail is a new `{ message, status }` object
- [x] Crate README (:160) and the comments that describe `viewer-error` (`image-viewer/src/lib.rs:387`, `components/src/chrome.rs:314`,
  `media.css:601`): `retry()`, `viewer-opened`, the host marks, `status`, and that a single failed tile does not
  raise `viewer-error`
- [x] Crate-level check of `retry()` and paging after a failure, if the crate has a JS test harness; otherwise the
  e2e cases below are the check
- [x] `media.rs`: stage message and status region, `rv__err` out of the bar, `rv__ctrls` hidden binding, the
  error/opened/init/retry expressions, signals, thumbnail marks; the doc comment at :549-561 rewritten (stage
  message; page-wide signal because of `MultipleImageViewers`)
- [x] `chrome.rs`: reword `RvViewerErrorLabel`; add `RvViewerRetry`, `ThumbNoImage`
- [x] `cpe.js`: `viewerErrorStatus(evt)`, `viewerFailedStatus(el)` and `viewerRetry(el)`; the selectors they read
  in the header list, and present in the page of `cpe_js_header_selectors_occur_in_a_reader_page` (its pages reader
  renders a viewer unit; if a selector is missing there, the test page gets it)
- [x] `media.css`: stage message (compact at a short canvas), `.rv__ctrls[hidden]`, status `:empty`,
  `image-viewer::part(error) { display: none }`, `.rv__canvas` focus rules, `.em-thumb.is-failed` tile; `.rv__err`'s
  rule (:606) removed
- [x] `media.css`: the bar never clipped — the canvas row's 12rem floor (:473) lowered and the comment at :460-472
  rewritten
- [x] `areas/access/cpe/CLAUDE.md` and `component-library.md` *JavaScript*: the thumbnail error mark joins the inline
  exceptions; `cpe.viewerRetry`, `cpe.viewerErrorStatus` and `cpe.viewerFailedStatus` described; whether the viewer
  controls in `media.rs` still count as "not following the rule yet" is restated
- [x] `just snap-accept //areas/access/cpe/components:cpe_components_test` and the `cpe-web` target (`snapshot_render_page_resource_detail_dark_en` embeds a viewer); review the viewer snapshots with `git diff`
- [x] e2e spec (new `viewer-error.spec.ts`), single-image cases on served pages — `/cpe/incunabula/strips/<id>`
  (record viewer, one image) and a book page (pages reader): IIIF `info.json` fulfilled with 404 → the message
  with "HTTP 404" shows, the bar's controls are hidden and out of the tab order, Tab from the stage reaches Try
  again, the bar's box lies inside `.rv-unit`'s; routes switched to succeed (CORS headers) → Try again → the viewer
  renders, the message hides and focus is on `.rv__canvas`; a request aborted (no status) shows the message without
  the detail line
- [x] e2e case: fail → Try again → fail again → the status text is filled again → Try again → succeed
- [x] e2e case: the info.json 404 is answered before DataStar loads (delay `datastar.js` by route) → the message still
  shows once the page has hydrated
- [x] e2e cases on a sequence record viewer with thumbnails, served same-origin from the record-viewer sequence
  snapshot (no served Incunabula page has one): image 2 fails → Try again → image 2 (not image 1) opens; image 2
  fails → page to image 3, which loads → the message hides and the controls return; a failed thumbnail shows the
  "no image" tile and its link keeps its accessible name
- [x] e2e case: WIDER on, then the image fails → the record head and body are no longer `inert`
- [x] e2e case: at 320 px and at 1280 px, in the normal state and in the error state, `.rv__bar`'s box lies inside
  `.rv-unit`'s, the canvas is taller than 0, and Try again lies inside `.rv__canvas`
- [x] e2e case (`chromium-nojs`): the stage message is not shown (static `hidden`), whatever the image does
- [x] `just test` passes
- [x] `just lint-e2e` passes
- [x] `viewer-error.spec.ts` passes, and the existing specs still pass now that their aborted viewers show the stage
  message (filtered runs, axe included)
- [x] One commit `fix(cpe): show a calm viewer error with Try again and never clip the bar (DEV-8028)`
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

### Final review (after Phase 6, before ship)

- [ ] `just check && just test` passes
- [ ] `just test-e2e-cpe` passes, the new specs included (with and without JavaScript, axe included)
- [ ] `eng:test-browser` on the Alice stand-in (`bash .claude/tmp/run-alice.sh`, run in the background; stopped
  afterwards), with the agent-browser CLI, at 320, 860, 861 and 1280 px: rail disclosure above the reader and
  closed, closed again after a chapter turn; title "Alice's Adventures in Wonderland", a character page's
  `.record__title` and the home page's "DaSCHland" fit and hyphenate; the desktop rail sticky while scrolling;
  keycaps on focus; viewer error on a character page; Incunabula unchanged. If the script or the Alice data is
  missing, check Incunabula only and say in the PR body that the Alice check was skipped
- [ ] `just commit-lint` passes; seven commits: one per phase and the plan's `docs(docs):` commit

## Acceptance Criteria

- [ ] A configuration whose incoming-links row can link to a compound parent whose detail page has no
  `compound-viewer source="$id"` loads with an `IncomingLinksParentWithoutReader` warning, in both arms, logged at
  activation and printed by `just validate-cpe`; the good fixture has none
- [ ] `config-language.md` names the check and no longer cites DEV-8085 as unvalidated
- [ ] `config-language.md` says `theme {}` is the only theming, a per-project stylesheet is not supported yet, lists
  the four prerequisites and DEV-8187
- [ ] At 320 px the page title (`.editorial h1`, and a plain record's `.record__title`) is about 36 px with
  `hyphens: auto`, and no word overflows its column (e2e); in the final visual check no word breaks without a hyphen;
  at ≥600 px it is 60 px as before
- [ ] At ≤860 px the contents rail is a closed disclosure above the reader, in both layouts, within the first screen
  at 320 px; opened, it lists the parts with the current one marked; at >860 px the rail is unchanged, in every engine
- [ ] In the contents layout, Left/Right with focus in the reader move to the previous/next chapter; a modifier, an
  input, the picker or the viewer suppress it, as in the pages layout
- [ ] Keycaps show only with focus in the reader and a fine pointer, in both layouts; the head pager shows "02 / 13" (zero-padded, as the brief shows)
- [ ] A failed image shows the message, the HTTP status when known, and Try again, which reloads the image; the bar
  keeps its height, its controls are hidden and unfocusable, and it is never clipped
- [ ] A failed thumbnail shows a "no image" tile, not the broken-image icon
- [ ] New strings exist in en/de/fr/it
- [ ] Accessibility: a keyboard-only pass at 320 px reaches the rail summary before the reader, opens it with
  Enter, and pages chapters with Left/Right from inside the reader; in the viewer's error state Tab skips the
  hidden controls and reaches Try again (`eng:test-browser` Phase 5.1)
- [ ] `just check && just test` and `just test-e2e-cpe` pass

## Dependencies & Risks

- **The rail disclosure needs no new CSS feature**: `details`/`summary` and the `:not([open]) +` sibling selector
  work in every supported engine, and the desktop rail's rules (grid item, sticky) do not change. The e2e suite runs
  Chromium only; the final visual check is the only check in another engine.
- **A `details` holding only its summary** is a disclosure whose content is its next sibling, not its child, so
  assistive technology gets the expanded state on the summary but no programmatic link to the list. The list follows
  the summary directly in reading order; accepted.
- **Hyphenation quality** depends on the browser's dictionary for the page's language; "DaSCHland" may hyphenate
  oddly. Accepted by the decision.
- **`viewer-error` status parsing** relies on OSD's message text; if the text changes, the detail line disappears and
  nothing else breaks. Network, CORS and aborted failures carry no status and show the message without it.
- **The crate change is shared.** `image-viewer`'s `viewer-error` detail becomes a plain `{ message, status }`
  object; a host that read other fields of OSD's event loses them. CPE reads none; any other host is checked with a
  repository-wide search for `viewer-error` before the change.
- **Lowering the canvas row's floor** can let the canvas shrink where the unit is short; the e2e case checks it stays
  above zero at 320 and 1280 px, and the visual check looks at it.
- **Incoming-links check on Incunabula.** No new warning is expected (Phase 1); one would mean the check is wrong.
- **e2e coverage of the contents layout** is through snapshot markup, not a served page; a regression in the
  server's fragment for chapter turns is outside it.

## Success Metrics

- At 320 px on Alice's `wonderland?page=SCH_002`, the contents control is within the first screen (was ~15,900 px
  down).
- Zero pages scroll sideways at the eight widths of `rail-layout.spec.ts` (as before).
- `just validate-cpe` output for Incunabula: same warnings as before Phase 1.

## Decisions taken in planning

Reversible choices the brief left open, taken without the owner (hands-off run):

| Id | Question | Options | Choice | Reason |
|---|---|---|---|---|
| D0 | Shipping (set by the session, recorded here) | one PR; a `gh stack` per phase | one draft PR, one commit per phase | The repository rebase-merges, so each phase lands as its own commit on `main`; the phases are small and share a reviewer |
| D1 | How to keep one list that is a closed disclosure ≤860 px and an always-shown rail >860 px | (a) closed `details` + `::details-content` forced visible on desktop, under `@supports`; (b) `details open` (facet panel); (c) second list copy; (d) JS; (e) a `details` holding only the summary, the list its next sibling, shown by `:not([open]) +` ≤860 px and always above | (e) | Changed in review from (a): in an engine without `::details-content` (Chrome < 131, Safari < 18.4, Firefox < 143) (a) puts the desktop rail behind a closed summary, against "desktop rail unchanged", and a closed `details` forced visible is exposed as collapsed to AT. (e) keeps one list, no JS, closed by default, and leaves the desktop rail's CSS as it is in every engine |
| D2 | Commit layout | one commit per phase; or code and docs split | one per phase | All phases are the `cpe` scope; `areas/access/cpe/CLAUDE.md` asks code and its docs in one commit |
| D3 | Cover `partner_href` / `reader_entry_href` in the DEV-8085 check | include; leave out | leave out | They reach `member_href` from other components with other bindings; the ticket names incoming-links rows only |
| D3a | Which rows the DEV-8085 check considers | every member class; only member classes without a detail page of their own, against the parent the rows pick | the latter | Mirrors `incoming_row_href` and the row query (lowest `parent_id`), so the warning fires only where a row really links with `?page=` |
| D4 | One set of `rel=prev/next` per article | `rel` on both pagers; on the main pager only | main pager only | The brief asks for one set; `pageKey` then finds the main pager's links without depending on DOM order |
| D5 | Keycaps on the pages layout's pager | yes; no | yes | Same focus-only cue for the same keys in both layouts |
| D6 | Fluid size on `.record__title`, `.cv-member__title`, `.cv-compound-head__title` | clamp all; hyphens only | clamp + hyphens on `.record__title`; `hyphens: auto` only on the other two | Changed in review: `.record__title` is 42 px only inside `.record--reader` (`@container book`, `record.css:834-838`) and 60 px on a plain record head at 320 px, where a long word overflows; the other two are 42 px at every width and fit |
| D7 | e2e for layouts Incunabula does not serve | add a contents reader to Incunabula's config; a second e2e project; snapshot markup | snapshot markup: `setContent` for CSS-only checks, a same-origin `page.route` page where `cpe.js`/DataStar run | `rail-layout.spec.ts` already uses snapshots; changing Incunabula's shipped config alters a production project. Amended in review: a `setContent` page has an opaque origin, so its module script and `@get`s would be cross-origin |
| D8 | `pageKey`'s `details` exclusion | `details:not(.cv-index)`; `.pk` (the picker) only; in Phase 4 or Phase 5 | `.pk`, in Phase 4 | The exclusion exists for the picker alone (its doc comment names "the page picker"); `.pk` frees the collapsed index's links. It also lets arrows act on the rail summary and `details.cv-aside__more`'s summary; neither uses the arrows |
| D9 | HTTP status in the error detail | parse from OSD's message in the crate; omit | parse, number only | Meets "HTTP status when known" without echoing arbitrary text into the page |
| D10 | Clear `$viewerError` | on Try again click; on `viewer-rendered`; on a new `viewer-opened` event | `viewer-opened`, and on the Try again click | Paging a sequence from a failed image to a good one opens it without Try again (once the crate pages after a failure, Phase 6); `viewer-rendered` fires per render. Amended in review: the click also clears it, so a repeated failure refills the status region and is announced again |
| D11 | Head pager semantics | `nav` landmark; plain group | plain `div`, no live region | Avoids two `nav`s with one label and a double announcement; its links share the main pager's names and targets |
| D12 | Thumbnail error mark | inline expression (crop-error precedent); `cpe.js` function | inline | A one-line expression like the crop-error marks; listed with them |
| D13 | Plan location and type | `docs/specs/2026-12-04-cpe-reader-follow-ups/01-fix-…-plan.md`, `type: fix`, `linear: DEV-8028` | as stated | Specs stay in this repo (`docs/specs/README.md`); three of six phases are fixes; DEV-8085/8086 are named in the body |
| D14 | Hidden WIDER/Details while expanded | leave as is; reset `$expand` and the rail on error | reset on error | Otherwise the record stays `inert` with its toggle hidden |
| D15 | Announcing the error | `role="status"` on the unhidden message; an always-present status region filled on error | always-present region, a sibling of the hidden wrapper | Unhiding a live region is announced unreliably; a live region inside a `hidden` ancestor announces nothing |
| D16 | `retry()` target page | the `page` attribute's image; the failed page | the failed page, unless a page queued by `goToPage` is pending | Retrying must reload what failed, and must not drop a page the visitor asked for before the first open failed |
| D17 | An error before DataStar binds its listener | accept a blank stage; show the crate's error until hydration; crate marks the host, `data-init` seeds the signals | host marks + `data-init` | Added in review: with the crate's error hidden by `::part(error)`, an early failure would otherwise show nothing |
| D18 | Signal scope of the viewer error | page-wide; per viewer | page-wide | Decided in review: a page cannot render two viewers (`MultipleImageViewers`, `validate.rs:4512-4528`) |
| D19 | DEV-8085 reader test | `compound-viewer source` equals the bound route's `$param`; `pairs_with_navigator` | the route parameter | `page_class_binding` binds a page whose `resource-detail` has no `id`, which `pairs_with_navigator` never pairs |

## References

- Brief: `.claude/tmp/brief-cpe-reader-followups.md` (local, not committed)
- Linear: DEV-8028 (points 1–4), DEV-8085, DEV-8086; follow-up DEV-8187
- Design canvas: https://claude.ai/artifact/RZCcH9pVCFmxDwsuAuPfKm
- `areas/access/cpe/core/src/validate.rs:362` (`validate_with_data`), :775/:810 (incoming-links checks), :1409/:1433/:1537
  (EmptyCompoundSource), :4512-4528 (`MultipleImageViewers`), :4595 (`pairs_with_navigator`), :5068
  (`page_class_binding`), :5104 (`check_class_routes`), :5202 (`build_class_routes`); `store/schema.sql:94-99`
- `areas/access/cpe/core/src/diagnostic.rs:239`, `fn severity` (~1170-1238)
- `areas/access/cpe/core/src/validate/facts.rs:35-78`; `areas/access/cpe/store/src/query.rs:99`, :1265
- `areas/access/cpe/components/src/component/links.rs:70-119`; `resource_detail.rs:907`
- `areas/access/cpe/components/src/component/compound_viewer.rs:322-359`, :387, :491-501, :607-647, :654-771,
  :1104, :1380-1451, :1466-1489
- `areas/access/cpe/components/src/component/media.rs:347`, :561, :694, :724, :1193-1339, :1539-1553
- `areas/access/cpe/components/src/chrome.rs:72`, :635, :2490
- `areas/access/cpe/components/style/record.css:662-741` (rail), :21, :744, :778/:834-838 (`@container book`), :955,
  :1075-1076 (`.pk__head` focus)
- `areas/access/cpe/components/style/grid.css:81`; `editorial.css:12-17`; `media.css:63-97`, :308-311, :432,
  :460-476, :524, :591, :606
- `areas/access/cpe/public/cpe.js:12-26`, :134, :148-170
- `areas/access/cpe/image-viewer/assets/image-viewer.js:399-410`, :595, :605-622, :628-638, :843-861, :1194, :1233,
  :1293-1300, :1667-1691
- `areas/access/cpe/web/tests/validation.rs:1341-1480`; `areas/access/cpe/web-e2e-tests/tests/rail-layout.spec.ts`,
  `book.spec.ts:171-226`, `support/test.ts`, `playwright.config.ts:40-54`
- `areas/access/cpe/components/src/component/project/incunabula/showcase.rs:45-51` (crop-error pair)
- `docs/specs/2026-11-25-dpe-facets-crawler-trap/01-fix-dpe-facets-crawler-trap-plan.md` (`::details-content` rejected
  for the DPE facet panel)
- `docs/src/cpe/config-language.md:1582-1588`, :2546+, :2610-2613, :2987-2990; `docs/src/cpe/component-library.md:63-96`
- Learnings: `docs/learnings/test-setup/insta-snapshot-accept-by-rename-keeps-assertion-line.md`;
  `dasch-specs/learnings/best-practices/maudfmt-adoption-no-check-mode-and-clippy-gotchas.md`
