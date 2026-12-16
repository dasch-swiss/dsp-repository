---
title: "feat: the metadata editor and the VRE bridge as two top-level apps of the deposit host"
type: feat
date: 2026-12-16
author: "Balduin Landolt"
status: reviewed(3)
linear: DEV-8593
linear_project: "VRE bridge: VRE project data into the Access Area"
prd: 01-deposit-app-routing-PRD.md
repositories:
  - name: dsp-repository
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/bridge-dashboard
---

# feat: the metadata editor and the VRE bridge as two top-level apps of the deposit host

## Overview

The editor's pages move from the root to `/editor` (`/editor/projects…`, `/editor/states`, `/editor/review…`,
`/editor/approved…`, `/editor/depositors…`); `/vre-bridge` stays; sign-in, infrastructure, `/api/v1` and `/` stay at
the root; the old editor paths answer 308 to the new ones until DEV-8594 removes them. Each app's base is declared once
in `deposit-shell`. The PRD (`01-deposit-app-routing-PRD.md`, decisions owner-approved on DEV-8593) is the source of
truth for behaviour; this plan decides mechanism and order. PRD item numbers (AC n) never appear in code comments
(`CONVENTIONS.md` *Comments*), and neither do phase numbers or decision ids.

**Ship shape.** One PR, layer 5 of the `gh stack` #724, on top of `feature/dev-8575-vre-bridge-overrides` (#723), branch
`feature/dev-8593-deposit-app-routing`. Its first commit is this spec (`docs(docs): specify and plan the deposit
area's app routing (DEV-8593)`); the phases below follow as commits, one per scope per phase
(`docs/src/git-conventions.md`), every subject ending in `(DEV-8593)`. The PR ticks `allow-many-commits`.

## Problem Statement / Motivation

The deposit host serves two apps since DEV-8575, but only the bridge has a base: the editor owns the root. The access
area already uses the shape wanted here (`/` redirects; DPE, CPE and DaTEI each under their own base). The routing
guide's reason for the root mount ("its own hostname, so a prefix buys nothing") no longer holds once the host serves
two apps.

## Proposed Solution

1. **App bases in `deposit-shell`** (Phase 1, no behaviour change). A module `deposit_shell::apps` declares
   `EDITOR = "/editor"` and `VRE_BRIDGE = "/vre-bridge"`, plus two `#[macro_export]` macros, `editor_path!` and
   `bridge_path!`, that expand to `concat!("/editor", $rest)` and `concat!("/vre-bridge", $rest)` so route tables and
   `const` hrefs stay `&'static str`. A unit test holds each macro's literal equal to its constant. The bridge's paths
   are rewritten from `bridge_path!` and `VRE_BRIDGE` with their values unchanged.
2. **The editor's pages under `/editor`** (Phase 2). Every route-table entry of editor-web and identity-web's
   depositors routes is declared with `editor_path!`; every link, form action, Datastar action and redirect is built
   from the macro (static) or `format!("{EDITOR}/…")` (dynamic). `deposit-shell`'s `Home::PROJECTS`, the menu and the
   bridge header's editor link follow. `/editor` and `/editor/` redirect to `/editor/projects`. A route-table test per
   web crate asserts that every route but `/`, `/editor` and `/api/v1/…` starts with its app's base followed by `/`.
3. **Old paths answer 308** (Phase 3). `deposit-server` gets `legacy.rs`: one table of the old bases, each mounted as
   `X` and `X/{*rest}` with `any()`, answering `308` with `Location: /editor` + the request's `path_and_query`
   verbatim. Merged in `build_router`, so it is traced and under the CSRF layer.
4. **E2E and a11y suites follow** (Phase 4): the Playwright specs and support files use the new paths; one spec pins
   a 308 from an old path in the browser.
5. **The preview comment** gets one row per app (Phase 5).
6. **The documentation** (Phase 6): `routing.md`'s *URL scheme*, ADR-0004's mount points and every guide, context
   file and doc that names an editor path.

## Decisions taken without the owner

The owner was not available while this plan was written. Each decision names its options and reason; none is
irreversible, and a reviewer may overturn any before execution.

- **D1. The base is a constant plus a `concat!` macro, not a function returning `String`.** Options: (a) `pub fn
  editor(rest) -> String`, route tables of `String`; (b) `const` + `macro_rules!` expanding to `concat!`; (c) a
  const-concat crate (`const_format`, not in `MODULE.bazel`); (d) literal full paths plus a prefix test, as the bridge
  does today. Chosen (b). `page_url.rs` inserts route templates into a `matchit::Router<&'static str>` and returns
  `&'static str` labels, and the route tables are `(&'static str, MethodRouter)`; (a) would need `Box::leak` or a
  type change through three crates. (c) adds a dependency for one concatenation. (d) leaves the base spelled at
  every site, which is what the owner asked to avoid. The macros are a new pattern in the repo: `concat!` takes only
  literals, so each macro repeats its base literal once, and the unit test in item 1 holds it equal to the constant.
  Dynamic paths use inline-format capture, `format!("{EDITOR}/projects/{shortcode}")`, never the macro inside
  `format!` (a format string expanded from a macro cannot capture variables). The macros take `$rest:literal` and
  hold a compile-time guard, `const _: () = assert!(matches!($rest.as_bytes(), [] | [b'/', ..]))` (no indexing, so
  no `unconditional_panic` lint on `""`), so
  `editor_path!("projects")` fails to compile instead of yielding `/editorprojects`. `#[macro_export]` places them
  at the crate root; `apps` re-exports them (`pub use crate::{bridge_path, editor_path};`), and callers write
  `deposit_shell::apps::editor_path!`, inside `deposit-shell` `crate::apps::editor_path!`. In Maud a macro or
  `format!` value is a parenthesised splice: `a href=(editor_path!("/projects")) {…}`. With the guard the macro expands
  to a block, not a literal, so it cannot nest inside another `concat!`; a longer static string (a test's expected
  Datastar expression) is built with `format!` and doubled JS braces. Production code never spells an action out:
  a `@get(`/`@post(` in a production `format!` fails `just check` (`check-datastar-attributes.sh`, rule 2), so
  actions keep coming from `shared_datastar` with the path as argument. The `formAction` fallback needs neither:
  `shared_datastar` writes it from the action it is given (`shared/datastar/src/lib.rs:188`). The design was
  compiled with `rustc` (edition 2021): the macro works in `const` items, `static` route tables, `Vec` entries
  and from a downstream crate through `deposit_shell::apps::editor_path!`, and `editor_path!("projects")` fails
  with E0080.
- **D2. The legacy redirects live in `deposit-server`, not in the capabilities' route tables.** Options: (a) each web
  crate declares its own old paths; (b) one table in the composition root. Chosen (b): the redirects are temporary
  and cross capabilities (`/depositors` is identity's), DEV-8594 removes one file and its tests, and keeping them out
  of `route_paths()` keeps the page-URL normalizer free of `{*rest}` templates (an old path's beacon is labelled as
  any unknown path is). "The root declares no capability route" holds: a redirect renders no capability page.
- **D3. `/editor` and `/editor/` answer `303 See Other` on `GET` (and `HEAD`), declared in editor-web's table.**
  Options: 303, 308. Chosen 303, as `/` and `/projects/{shortcode}` already answer: the target is a page choice, not a
  moved resource. Other methods get axum's 405, as every `GET`-only route does. Neither path enters the prefix test's
  exception list beyond being the base itself: the test's exceptions are `/`, `/editor` and
  `/api/v1/approved-records` (`/editor/` passes the prefix check). `/editor` is a known telemetry template, labelled
  `/editor`.
- **D4. Old paths are matched as `X` and `X/{*rest}`, for `/projects`, `/states`, `/review`, `/approved`,
  `/depositors`.** `/projectsfoo` does not match (404, as today); `/projects/` does not match a non-empty wildcard and
  stays a 404, as today; `/states/x` redirects to `/editor/states/x`, which answers 404, as `/states/x` does today.
  The `Location` is `"/editor"` + `uri.path_and_query()` as received, never decoded or re-encoded; since it always
  starts `/editor/`, no input can make it protocol-relative. `path_and_query()` is an `Option`; the handler falls back
  to `uri.path()`, never `unwrap()`. `any()` covers every method; a cross-site non-`GET` still gets the CSRF layer's
  403 first. The legacy router sets no `fallback` (merging two routers with fallbacks panics). Browsers cache a 308,
  which would outlive DEV-8594's removal; `build_app`'s `Cache-Control: private, no-store` layer (`router.rs:93-99`)
  already covers it, and Phase 3 pins that header on the redirect.
- **D5. `/` stays in editor-web's table.** Moving it to `deposit-server` would make the root declare a page handler;
  it is out of the PRD's scope. It is one of the three exceptions of the prefix test (with `/editor` and
  `/api/v1/approved-records`).
- **D6. Stale tabs.** A tab loaded before the deploy holds old URLs; its next Datastar `POST` goes through the 308
  (`fetch` follows it with method, body and the `Datastar-Request` header, same-origin, so `Sec-Fetch-Site` stays
  `same-origin`). Accepted without a reload prompt; Phase 3 pins the server side and Phase 4 a browser page load
  through the 308; the browser's replay of a `POST` rests on the Fetch standard and is not tested in the browser.
- **D7. `safe_next` is unchanged.** It already admits `/editor/…`; an old `?next=/projects/…` from a bookmark lands
  through one 308. No prefix allowlist is added.

## Technical Considerations

- **Not `nest`.** `Router::nest` strips the prefix from `parts.uri`, which `page_of`
  (`editor/web/src/handlers/mod.rs:54`), `destination` (`handlers/auth.rs:32`), `Viewer.path` / `BridgeViewer.path`
  (`shell/src/view.rs:21`, `:33`; read for `aria-current` at `header.rs:46` through `is_current`, `:139-142`) and
  identity's `guard.rs` (`:79`, `:144`) read. Full paths keep them correct without change. `is_current` is a prefix
  match, so `/editor` itself must never be a menu href (it would mark every editor page).
- **Kept at `/`.** `Home::START` (`view.rs:68`) and the header logo (`header.rs:25`, `:31`) stay `/`: `/` redirects by
  account, and pointing them at `/editor/projects` would send a Staff-only account to a 403.
- **Route precedence.** `/editor/projects/new` still outranks `/editor/projects/{shortcode}` (static over parameter).
  The legacy wildcards share no prefix with any `/editor/…`, `/vre-bridge…`, `/login…`, `/assets` or `/vendor` route;
  a router-build test in Phase 3 assembles `build_app` and so catches an overlap panic at test time.
- **Sign-in destinations.** `login_url` is built from the request path, so a signed-out `GET /editor/review` goes to
  `/login?next=/editor/review`; after sign-in `destination_or_root` lands there. Google's `next` cookie works the same.
- **Cookies.** `__Host-` with `Path=/`: unchanged, so a pre-deploy session stays valid.
- **Telemetry.** `page_url.rs` labels from the three `route_paths()`; with D1 the new templates arrive without edits
  to the normalizer. Its tests (`page_url.rs:63-118`) move to the new URLs and add `/editor`, which labels as `/editor`
  (D3 declares it in editor-web's table, so it is a known template), and an old path, which labels as unknown.
- **Sign-in `next` across the deploy.** A Google sign-in started before the deploy carries `next=/projects/…` in its
  10-minute cookie (`google_tests.rs:237`); `safe_next` admits it and it lands through one 308. `MAX_NEXT_LEN` (256,
  `sign_in.rs:8`) leaves room for the 7 added characters.
- **Snapshots.** Nine insta snapshots under `editor/web/src/pages/snapshots/` carry editor hrefs and are re-accepted
  in Phase 2; the review diff shows only the prefix.
- **Visible text.** `identity/web/src/pages/login.rs:103` (`/depositors`) and `editor/web/src/pages/projects.rs:123`
  (`/projects/{shortcode}`) render paths as text; they render the new ones from the base.
- **Security.** No control changes: CSRF covers the legacy routes (declared above the CSRF layer), the redirect target
  is same-origin by construction, cookies and security headers are untouched. The reviewers in `eng.yaml`
  (`reference`, `security`, `accessibility`, `ivan`) apply.
- **Accessibility.** No control or view changes: only `href`s, `action`s and two text hints change. The a11y suite runs
  over the new URLs at the final review.

### Inventory (2026-12-16, this branch)

About 600 path literals in 35 `.rs` files, test code included. Production: editor-web route table
(`routes.rs:77-158`, 18 entries, plus `/` at `:60` and `/api/v1/approved-records` at `:65-72`), handlers (`review.rs`,
`projects.rs`, `sections.rs`, `entities.rs`, `mod.rs`, `auth.rs`, `approved.rs`), pages (`projects.rs`, `review.rs`,
`section.rs`, `approved.rs`, `states.rs`), `entity/`, `form/widgets.rs` (production paths come from the caller;
literals there are test-only), `shell.rs` (`root` at `:77-84`, its doc at `:75-76`); identity-web `routes.rs:85-88`,
`handlers/depositors.rs`, `pages/depositors.rs`, `handlers/guard.rs`, `pages/login.rs`; deposit-shell `view.rs:60-124`
(`Home` `:60-70`, menu hrefs `:99-112`), `components/global/header.rs` (`/vre-bridge` at `:55` and `:82`, the bridge
header's editor link `/projects` at `:112`), `lib.rs:5-14`; vre-bridge-web `lib.rs:17-33`, `overrides.rs:19`
(`OVERRIDES_HREF`), `:22` (`CONFIRM_HREF`), and vre-bridge-server `web.rs:73-87` (`STATUS_HREF` `:87`),
`UNCHANGED_HREF` (`web.rs:536`) (bridge paths, unchanged values). Doc comments naming editor paths:
`editor/core/src/form/registry.rs` (`:192`, `:690`, `:1190`, `:1262`), `editor/core/src/records.rs:30`,
`pages/states.rs:1`, `shell.rs:75-76`. Tests: editor-web and identity-web `routes.rs` Staff tables, `fixtures.rs`,
`google_tests.rs`, `handlers/login.rs:1131-1134`, `tests/depositor_vocabulary.rs`,
`handlers/projects.rs:875-888` (`every_static_segment_under_projects_is_a_refused_shortcode`); identity-web golden
`testdata/login-without-google-next-and-error.html`; deposit-server `cross_capability.rs`, `csrf.rs`, `page_url.rs`,
`removed_account.rs`, `router.rs`, `router_google_tests.rs:161`, `:167`; vre-bridge-web `lib.rs:126` and
`vre-bridge/server/src/web_tests.rs:148` (the 403 page's home), `:217` (the header's editor link); shell
`pages/forbidden.rs:30`, `header.rs` tests. Playwright: 32 `.ts` files under `areas/deposit/editor/web-e2e-tests/tests`
(27 carry editor paths), ~115–160 path uses, no route helper; `playwright.config.ts` only in a comment (`:60`).
`shell/src/sign_in.rs`' test paths are generic examples of `safe_next` and stay.

## Implementation Phases

Per-phase verification: `bazel test //<package>/...` on the changed packages while iterating (`CLAUDE.md`), then
`just check` and `just test` at the end of each phase (Bazel reruns only what changed). Every commit builds and passes
`just check` (`docs/src/git-conventions.md`); inside Phase 2, a cross-crate test may stay red until the phase's later
commit that moves it. The deposit-shell commit turns red the home and editor-link assertions of editor-web
(`shell.rs:156`, `:250`, `:254`, `handlers/auth.rs:400`, `:427`, `handlers/projects.rs:586`), identity-web
(`handlers/guard.rs:248-249`), vre-bridge (`web/src/lib.rs:126`, `server/src/web_tests.rs:148`, `:217`) and
deposit-server (`router.rs:233-234`) until each crate's commit. The editor-web and identity-web commits likewise
leave deposit-server's integration tests that request old paths (`cross_capability.rs`, `csrf.rs`,
`removed_account.rs`, `router.rs`, `router_google_tests.rs`, `page_url.rs`) red until the deposit-server commit.
`docs/src/git-conventions.md` requires each commit to build and pass `just check`, not `just test`, so this is
allowed; every commit that leaves a test red names those tests in its body, and `just test` is green at each phase's
end. The E2E and a11y suites and the browser check run once, at the final review.

#### Phase 1: The app bases, declared once in deposit-shell

No behaviour change: the bridge's paths take their base from `deposit-shell`; the editor's are untouched.

### dsp-repository

- [ ] Test first (`shell/src/apps.rs`): `editor_path!("")` equals `EDITOR`, `bridge_path!("")` equals `VRE_BRIDGE`, and
      `editor_path!("/projects")` is `"/editor/projects"`; fails until the module exists
- [ ] Add `deposit_shell::apps` with `EDITOR`, `VRE_BRIDGE`, `editor_path!` and `bridge_path!` (`#[macro_export]`,
      re-exported from `apps`, each with the leading-slash `const` assert of D1), module doc saying why a macro
      (`&'static str` route templates), that a path of either app is built from it, and never inside `format!`
- [ ] The shell's bridge paths from `bridge_path!`/`VRE_BRIDGE`: `Home::BRIDGE` (`view.rs:69`) and the header's
      `/vre-bridge` links (`header.rs:55`, `:82`); values unchanged
- [ ] Commit `feat(deposit-shell): declare the editor's and the VRE bridge's bases once (DEV-8593)`
- [ ] Rewrite vre-bridge-web's `NAV`, `NAV_WITH_OVERRIDES`, `HISTORY_HREF`, the refresh href (`lib.rs:17-33`),
      `OVERRIDES_HREF` and `CONFIRM_HREF` (`overrides.rs:19`, `:22`), and vre-bridge-server's `routes()` (`web.rs:73-84`),
      `STATUS_HREF` (`:87`) and `UNCHANGED_HREF` (`:536`) from `bridge_path!`/`VRE_BRIDGE`; values unchanged
- [ ] Test: every path in `VreBridge::every_route_path()` starts with `VRE_BRIDGE` and is either it or it followed by `/` (catches a bridge route declared outside its base)
- [ ] While iterating, `bazel test //areas/deposit/shell/... //areas/deposit/vre-bridge/...`; `web_tests.rs` unchanged
- [ ] Commit `refactor(vre-bridge): build the bridge's paths from its declared base (DEV-8593)`
- [ ] `just check` passes
- [ ] `just test` passes
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: The editor's pages under /editor

### dsp-repository

- [ ] Test first (editor-web `routes.rs` tests): every route in `routes()` but `/`, `/editor` and
      `/api/v1/approved-records` starts with `EDITOR` + `/`; `GET /editor` and `GET /editor/` answer 303 to
      `/editor/projects`; `GET /projects` is no longer an editor route (404 from the editor router alone); the Staff
      route test lists `/editor` and `/editor/` (303, no auth extractor) and has a signed-out case for them
- [ ] Test first (identity-web `routes.rs` tests): every depositors route starts with `EDITOR` + `/`; `/login…` and `/logout` do not
- [ ] Test first (editor-web `shell.rs` tests of `root`, the `root_as` helper at `:160`; `:190` expects `/projects`
      today): an RDU or depositor account is sent to `/editor/projects`, a Staff-only one to `/vre-bridge`, no session
      to `/login`
- [ ] Test first (`handlers/projects.rs:875-888`, `every_static_segment_under_projects_is_a_refused_shortcode`): strip
      `format!("{EDITOR}/projects/")` instead of `"/projects/"`, and assert that at least one static segment (`new`)
      was checked, so the test cannot pass vacuously after the move
- [ ] deposit-shell: `Home::PROJECTS` (`view.rs:67`), the menu's four hrefs (`view.rs:99-112`) and the bridge header's
      editor link (`header.rs:112`) from `editor_path!`; `Home::START` and the logo stay `/`; `lib.rs:5-14` module doc
      names the bases instead of "string literals … no compiler checks"; shell page tests (`forbidden.rs:30`,
      `header.rs`) assert the new hrefs; negative assertions that mean "no editor link" (`header.rs:249`, `:352`)
      check `/editor/projects`, since `!contains("/projects")` would still hold for `/editor/projects`; `is_current`
      tests (`header.rs:280-285`) use the new paths and add `!is_current("/editor/projects", "/projects/0801")`
- [ ] Commit `feat(deposit-shell): link the editor's pages under /editor (DEV-8593)`
- [ ] editor-web: every route-table entry from `editor_path!`; `/editor` and `/editor/` routes (D3); the module doc's
      "no `/editor` prefix" paragraph (`routes.rs:6-8`) says the editor's pages are under its base because the host
      serves two apps
- [ ] editor-web: every link, form action, `formaction`, Datastar action, `Redirect::to` and `navigate(…)` target
      (`handlers/mod.rs:65`, which takes its URL verbatim) in `handlers/`, `pages/`, `entity/`, `form/widgets.rs` and
      `shell.rs` built from `editor_path!` or `format!("{EDITOR}/…")`; the `evt.submitter?.formAction || '…'` fallback
      comes from the action passed to `shared_datastar` (`shared/datastar/src/lib.rs:188`), so it follows, and its
      test expectations (`entity/mod.rs:1225`, `pages/section.rs:1880`, `handlers/entities.rs:1259`) move; doc
      comments naming an editor path (`shell.rs:75-76`, `pages/states.rs:1`, `editor/core/src/form/registry.rs`,
      `records.rs:30`) follow
- [ ] editor-web: the project list's hint (`pages/projects.rs:123`) renders `/editor/projects/{shortcode}`
- [ ] editor-web: re-accept the nine insta snapshots; their diff changes only hrefs
- [ ] editor-web: test that no rendered page of the test fixtures (project list, section, entity form, review, approved,
      states) carries an `href="/…"`, `action="/…"`, `formaction="/…"` or `'/…'` inside a `data-on:` value whose path
      is not `/` or under `/editor/`, `/vre-bridge`, `/login`, `/logout`, `/assets` or `/vendor` (catches a link missed
      by the sweep), and whose text with tags stripped names no `/(projects|states|review|approved|depositors)\b` not
      preceded by `/editor` (catches a third path hint beside the two named above); and that no `navigate` response
      body of the handler tests targets an old base
- [ ] editor-web: the Staff route test, `fixtures.rs` and `tests/depositor_vocabulary.rs` use the new paths
- [ ] While iterating, `bazel test //areas/deposit/editor/...`
- [ ] Commit `feat(editor): serve the editor's pages under /editor (DEV-8593)`
- [ ] identity-web: depositors routes from `editor_path!`; every depositors link and `Redirect::to`
      (`handlers/depositors.rs`, `pages/depositors.rs`); the login page's hint (`pages/login.rs:103`) renders
      `/editor/depositors`; the golden `testdata/login-without-google-next-and-error.html`, `handlers/login.rs:1131-1134`,
      its route tests, `handlers/guard.rs`' tests (the 403 homes at `:248-249`; the `next_from`/`destination_or_root`
      examples at `:195`, `:268` move too, so the final grep needs no exception for them) and `google_tests.rs`
      follow; one `google_tests.rs` case with `next=/editor/review` and one with a
      pre-deploy `next=/projects/0801` (lands on the old path, which the 308 then carries)
- [ ] While iterating, `bazel test //areas/deposit/identity/...`
- [ ] Commit `feat(identity): serve the depositors pages under /editor (DEV-8593)`
- [ ] vre-bridge: `web/src/lib.rs:126` and `server/src/web_tests.rs:148` (the 403 page's home) and `:217` (the header's
      editor link) expect `/editor/projects`
- [ ] Commit `test(vre-bridge): expect the editor link under /editor (DEV-8593)`
- [ ] deposit-server: `router.rs` module doc (`:6-8`) says the same as editor-web's; `page_url.rs` tests use the new
      URLs, pin `/editor/projects/{shortcode}`-style labels and label `/editor` as `/editor`; `cross_capability.rs`,
      `csrf.rs`, `removed_account.rs`, `router.rs` and `router_google_tests.rs:161`, `:167` use the new paths
- [ ] While iterating, `bazel test //areas/deposit/server/...`
- [ ] Commit `feat(deposit-server): label and test the editor's pages under /editor (DEV-8593)`
- [ ] `just check` passes
- [ ] `just test` passes
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: Old editor paths answer 308

### dsp-repository

- [ ] Test first (`deposit-server/src/legacy.rs`, over `build_app`): for each old base, `GET X` and `GET
      X/a/b?c=d%20e&f=%2F` answer 308 with `Location` `/editor` + the same path and query, byte for byte
- [ ] Test first: a same-origin `POST /projects/0801/sections/basic` (with `Sec-Fetch-Site: same-origin`) answers 308 to
      `/editor/projects/0801/sections/basic`, not 405 or 403 (the method is kept)
- [ ] Test first: a cross-site `POST /projects/0801/sections/basic` answers the CSRF 403, not 308
- [ ] Test first: `HEAD /review` answers 308; `GET /projectsfoo`, `GET /projects/` and `GET /editor/nope` answer the
      area's 404, never a redirect (with `GET`: an unrouted non-`GET` reaches the static-file fallback and answers
      405, `router.rs:488-490`)
- [ ] Test first: `/vre-bridge`, `/vre-bridge/history`, `/api/v1/approved-records`, `/login`, `/logout`,
      `/telemetry/collect`, an `/assets/…` file, `/healthz` and `/` answer as before (no 308)
- [ ] Test first: `normalize_page_url("/projects/0801")` gives the unknown-path label (old paths stay out of the templates)
- [ ] Test first: a legacy 308 carries `Cache-Control: private, no-store` (a browser-cached 308 would outlive DEV-8594)
- [ ] Test first: signed out, `GET /projects/0801` answers 308 to `/editor/projects/0801`, which answers the redirect to
      `/login?next=/editor/projects/0801`; a Staff-only session following the 308 gets the 403 page with the
      `/vre-bridge` home; a depositor following `GET /review` through the 308 gets the 403 page with the
      `/editor/projects` home
- [ ] Add `legacy.rs`: the five old bases, `X` and `X/{*rest}` with `any()`, `Location` from `uri.path_and_query()`
      (falling back to `uri.path()`), no `fallback`; module doc says they are temporary, that DEV-8594 removes them, and
      that `build_app`'s `no-store` keeps browsers from caching them; merged in `build_router` with the capabilities'
      routers
- [ ] While iterating, `bazel test //areas/deposit/server/...`
- [ ] Commit `feat(deposit-server): redirect the editor's old paths to /editor (DEV-8593)`
- [ ] `just check` passes
- [ ] `just test` passes
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: The E2E and accessibility suites follow

### dsp-repository

- [ ] Every Playwright spec and support file under `areas/deposit/editor/web-e2e-tests/tests` (`accessibility.spec.ts`,
      `shell.spec.ts`, `support/auth.setup.ts`, `support/review.ts`, `support/depositors.ts`, `support/proposals.ts`, …;
      27 of the 32 files carry editor paths) and the comment at `playwright.config.ts:60` use the new paths;
      `?next=/projects` becomes `?next=/editor/projects`; URL filters on awaited requests (`editor/CLAUDE.md`, *Running
      Tests*) match the new paths, or a test that awaits a control's request waits forever
- [ ] Add one spec: a signed-in page load of `/projects/<shortcode>` ends on `/editor/projects/<shortcode>/sections/…` (a bookmark from before the move still lands)
- [ ] `just lint-e2e` passes (it lints all four E2E packages, so in a fresh worktree `npm ci --prefix` each of
      `areas/access/dpe/web-e2e-tests`, `modules/mosaic/playground-e2e-tests`, `areas/deposit/editor/web-e2e-tests`
      and `areas/access/cpe/web-e2e-tests` first); the suites themselves run at the final review
- [ ] `just check` passes
- [ ] Commit `test(editor): follow the editor's pages to /editor in the E2E and accessibility suites (DEV-8593)`
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 5: One preview link per app

### dsp-repository

- [ ] `.github/workflows/cloud-run-editor-pull-request.yml`: the bot comment's `Preview URL` row becomes `**Editor**` →
      `<url>/editor/projects` and `**VRE Bridge**` → `<url>/vre-bridge`, laid out as
      `cloud-run-dpe-pull-request.yml:177-182`; a one-line comment says one row per app
- [ ] `just check` passes (it does not lint workflows; the PR's own preview run exercises the changed comment step)
- [ ] Commit `chore(ci): link each deposit app from the editor preview's comment (DEV-8593)`
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 6: The documentation

### dsp-repository

- [ ] `docs/src/editor/routing.md` *URL scheme*: the editor's pages are under `/editor` because the host serves two
      apps, the VRE bridge under `/vre-bridge`; sign-in, infrastructure and `/api/v1` at the root; a prefix on the
      editor's own host does not revive the rejected shared-host option (the CSRF reason stands); the table lists the
      new paths, `/editor`, and the old paths' 308 as temporary (DEV-8594)
- [ ] `docs/src/editor/` `authentication.md`, `operations.md`, `architecture.md`, `review.md`, `project-form.md`,
      `project-representation.md`, `publishing-to-git.md`, `entity-proposals.md`, `google-oauth-client.md`,
      `persistence.md`, `rendering.md`, `status.md`: every editor path is the new one (the OAuth callback and `/api/v1`
      unchanged)
- [ ] `areas/deposit/editor/CLAUDE.md` (the "root-mounted" invariant becomes "each app under its base, declared in
      `deposit_shell::apps`"; the paths in *Authorization* and `/states` in *Depositor-facing vocabulary*),
      `areas/deposit/editor/CONTEXT.md` (`:67`, `:78`, `:143`, `:144`),
      `areas/deposit/identity/CLAUDE.md` if it names a path, `areas/deposit/vre-bridge/CLAUDE.md` and `CONTEXT.md`
- [ ] Commit `docs(editor): describe the editor's pages under /editor (DEV-8593)`
- [ ] `areas/deposit/docs/adr/0004-two-capabilities-identity-and-editor.md`, rewritten in place (`docs/adr/CLAUDE.md`):
      the shape records the mount points (editor `/editor`, VRE bridge `/vre-bridge`, sign-in, infrastructure and
      `/api/v1` at the root, `/` a redirect by account), the shell's sentence on route literals names
      `deposit_shell::apps`, and its `Enforced by:` names the route-table prefix tests; the commit body records the old
      state (root-mounted editor, literal routes); ADR-0003's `/states` and `/approved` (`:17`, `:18`) follow (ADR-0002
      names no editor path)
- [ ] `areas/deposit/server/CLAUDE.md` names the legacy redirects in *Router assembly*
- [ ] Commit `docs(deposit-server): record the deposit host's mount points (DEV-8593)`
- [ ] `docs/src/workflows.md` and `docs/src/repo_structure.md`, if they name an editor path
- [ ] Refresh `ARCH-MAP.md` with `/dune:dune-map` (fingerprints of the changed components; route mentions, the
      "root-mounted on the editor's own hostname" wording included)
- [ ] Commit `docs(docs): refresh ARCH-MAP.md for the deposit apps' bases (DEV-8593)`
- [ ] `just check` passes
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Final review (after Phase 6)

One review across the whole layer (`eng:eng-review`, reviewers from `eng.yaml`), then:

- `just check && just test` passes.
- `rg '/(projects|states|review|approved|depositors)\b' areas/deposit docs/src ARCH-MAP.md` shows no old editor path
  outside `legacy.rs` and its tests, the Phase 3 and Google pre-deploy `next` tests, and `safe_next`'s generic
  examples; matches under `/editor/`, `/vre-bridge/projects/…`, `/vre-bridge/overrides`, `/api/v1/` and DPE's or
  CPE's own `/projects` are expected.
- `npm ci --prefix areas/deposit/editor/web-e2e-tests`, then `just test-e2e-editor` and `just test-a11y-editor` pass.
- `eng:test-browser` once, on a local `deposit-server`: sign in as RDU, Staff-only and depositor; `/` lands on each
  home; the header menu and the cross-links between the editor and the bridge work; an old bookmark lands.

## Acceptance Criteria

- [ ] Each editor page answers at `/editor/…` exactly as it answered at its old path (PRD 1, 2), proven by the moved Rust tests and the E2E suite
- [ ] `/vre-bridge…`, `/login…`, `/logout`, `/healthz`, `/telemetry/collect`, `/assets`, `/vendor`, `/api/v1/approved-records` unchanged (PRD 3–6)
- [ ] `/` redirects by account to `/editor/projects` or `/vre-bridge` or `/login`; `/editor` and `/editor/` to `/editor/projects` (PRD 7, 8)
- [ ] Old paths answer 308 with path remainder and query kept, method kept, CSRF still first (PRD 9)
- [ ] No rendered page or redirect names an old editor path, visible text included (PRD 10)
- [ ] Bases declared once in `deposit_shell::apps`; prefix tests per route table (PRD 11)
- [ ] Telemetry labels are the new templates (PRD 12); a pre-deploy session cookie stays valid (PRD 13: `Path=/` stays
      pinned by `identity/web/src/handlers/cookie.rs` and `google_tests.rs`)
- [ ] The preview comment has an Editor and a VRE Bridge row (PRD 14)
- [ ] Docs, ADR-0004 and module comments name the new paths and the new reason (PRD 15)
- [ ] The a11y suite passes over the new URLs

## Dependencies & Risks

- **Stack.** Layer 5 of #724; a change to #723 below is restacked with `gh stack` (see the `gh-stack` skill).
- **A missed link** renders an old path that still works through the 308, so nothing visibly breaks: the Phase 2
  rendered-page scan and the final grep catch it.
- **Merge conflicts** with layers below that touch the same route tables; rebase when #723 changes.
- **The macro pattern is new**; if a reviewer rejects it, D1's option (d) is the fallback with the same tests.
- **Datastar through a 308** relies on `fetch` keeping method, body and headers on a same-origin 308 (Fetch standard);
  Phase 4's spec covers a page load, the server tests cover the `POST`.
- **External links** (mails, docs on other sites) that point at old paths keep working until DEV-8594.

## Success Metrics

- Every Rust and Playwright test that passed before the move passes after it, against the new paths.
- The final grep finds no old editor path in production code or docs outside `legacy.rs`.

## References

- PRD: `01-deposit-app-routing-PRD.md`; follow-up: DEV-8594 (remove the 308s).
- Route tables: `areas/deposit/editor/web/src/routes.rs:54-160`, `areas/deposit/identity/web/src/routes.rs:52-110`,
  `areas/deposit/vre-bridge/server/src/web.rs:73-87`.
- Composition: `areas/deposit/server/src/router.rs:120-151`; normalizer `areas/deposit/server/src/page_url.rs:31-51`.
- Shell: `areas/deposit/shell/src/view.rs:60-120`, `components/global/header.rs`, `sign_in.rs:45-57`.
- Access-area pattern: `areas/access/server/src/serve.rs` (one host, one base per app),
  `.github/workflows/cloud-run-dpe-pull-request.yml:177-182`.
