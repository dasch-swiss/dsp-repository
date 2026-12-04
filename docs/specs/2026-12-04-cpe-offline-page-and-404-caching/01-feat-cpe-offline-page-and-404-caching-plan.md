---
title: "feat: a designed page for an offline CPE project, no-store on every CPE 404, ADR-0013 accepted"
type: feat
date: 2026-12-04
author: "Balduin Landolt"
status: implemented
repositories:
  - name: dsp-repository
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/cpe-easy-hardening
  - name: dsp-incubator
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-incubator
linear: DEV-8027
linear_project: Harden the CPE engine
---

# A designed page for an offline CPE project, no-store on every CPE 404, ADR-0013 accepted

## Overview

Three small items from the *Harden the CPE engine* project:

- **DEV-8027** (dsp-repository): a CPE project that failed to activate answers 503 on its prefix with a plain
  page. It gets a designed page in CPE's bare chrome; status and headers stay as they are.
- **DEV-8028, point 5** (dsp-repository): 404s inside a served project (an unknown resource id, the fragment
  handlers, `_assets`, `_static`, the viewer assets) carry no `Cache-Control`. One response layer over the
  activated router gives every 404 `Cache-Control: no-store`.
- **DEV-7802** (dsp-incubator): `cpe/docs/adr/0013-…` moves from *Proposed* to *Accepted* with the date.

Shipping: one dsp-repository PR with one commit per issue (`allow-many-commits`), plus one dsp-incubator PR.
Points 1 to 4 of DEV-8028 are out of scope.

## Problem Statement / Motivation

- ADR-0007 decides that "the page a project answers while offline is a designed page" and lists the gap as
  *Not yet in code* (DEV-8027). The plain page today is the one CPE also answers before activation, when every
  path, the static files included, answers 503 and the page can load nothing.
- CPE's not-found page sends `no-store` since #632, because the next re-activation may serve what is missing
  now. The other 404s of a served project do not, so a cache may keep them.
- ADR-0013's amendment of 2026-10-23 records that its "takes effect when" condition is met and leaves the
  acceptance to the owner, who has decided it.

## Decisions settled with the owner (2026-12-04, also on the Linear issues)

1. The offline page is in **CPE's bare chrome**, the shell of CPE's own not-found page (`site_page` in
   `areas/access/cpe/web/src/page.rs`), in a built-in language (`cpe_core::lang::resolve_builtin`) and the
   requested appearance. It loads the shared files from `<base>/_static/…`, which are served while CPE is
   activated.
2. It says the project is temporarily unavailable, names **neither the project nor the cause**, and links
   to the overview.
3. The 503 **before activation** (`Cpe::router`'s `None => unavailable::response()` in
   `areas/access/cpe/server/src/lib.rs`) stays the plain page that loads no file.
4. Point 5 is **one response layer** over the activated router, not a header at each 404 site.
5. One dsp-repository PR with two commits; DEV-7802 is its own dsp-incubator PR.

## Proposed Solution

### DEV-8027

- `cpe-components` `chrome.rs`: three new `ChromeMsg` variants, each with an `L4 { en, de, fr, it }`:
  - `UnavailableCode`: "503 — temporarily unavailable" (mirrors `NfCode`'s "404 — not found").
  - `UnavailableTitle`: "This project is temporarily unavailable".
  - `UnavailableMsg`: "Please try again in a few minutes." (no cause, no project name).
  The way out reuses `NfAllProjects` ("All projects") linking to `base.home()`.
- `cpe-web` `page.rs`: `pub fn render_unavailable_site(base, lang, appearance) -> Markup`, built like
  `render_not_found_site` from `resource_detail::render_notfound_shell(false, UnavailableCode,
  UnavailableTitle, Some(UnavailableMsg), Some((NfAllProjects, &home)), None)` and `site_page`.
  `site_page` gains a `title: &str` argument so the page's `<title>` names its state
  ("<UnavailableTitle> — CPE"); the overview and the not-found page pass `SITE_TITLE` and are unchanged
  (WCAG 2.4.2: a page title that tells the state apart).
- `cpe-server`:
  - `unavailable.rs` keeps the plain page and gains a function that wraps a given body with the same status
    and headers, so `RETRY_AFTER` and the header set stay in one place, e.g.
    `pub(crate) fn response_with(page: Markup) -> Response`, with `response()` = `response_with(page())`.
    The module doc says the plain page is the answer before activation, and the designed one is a failed
    project's.
  - `router.rs` `fallback_handler`: the failed-project branch reads `RequestedLang`/`RequestedAppearance`
    first (move the extension reads above the check) and answers
    `unavailable::response_with(cpe_web::page::render_unavailable_site(&base, &lang, appearance))`.
    It echoes nothing from the request, like the not-found branch. The doc comment's 503 bullet and the
    "never returns early with anything but the 503 above" sentence are updated.

### DEV-8028, point 5

- `cpe-server` `request.rs`: `pub(crate) async fn no_store_on_not_found(response: Response) -> Response`,
  used as `axum::middleware::map_response(...)`: when the status is 404 and the response has no
  `Cache-Control`, insert `Cache-Control: no-store`. A response that already carries one is untouched.
- `activation.rs` `load_all`: add it innermost, directly after `router::build(...)` and before
  `robots_for_hidden_projects`, so every route and the fallback of the activated router are covered, the base's and each project's `_static`, `_assets` and the viewer assets included.
  Not in `Cpe::router`: the pre-activation answer is a 503 and needs nothing.
- The fallback's own explicit `no-store` stays (the layer only fills in a missing header); the router-only
  tests that build a bare `Router` keep asserting it.

### DEV-7802 (dsp-incubator)

- `cpe/docs/adr/0013-new-projects-are-prototyped-against-a-vendored-monorepo-cpe.md`: the status line reads
  `**Status:** Accepted (2026-12-04). Proposed 2026-09-25; its "takes effect when" condition (dsp-repository's
  ADR-0007 accepted, the monorepo CPE serving Incunabula) is met, see the amendment of 2026-10-23 (a).
  Supersedes ADR-0001 (crate layout).` The amendment record stays as written: the incubator's ADR series keeps
  its history (`cpe/docs/adr/README.md`), unlike dsp-repository's.
- `cpe/docs/adr/README.md`: the index row of 0013 reads `Accepted (2026-12-04)`.
- `cpe/CLAUDE.md`: its sentence that the status stays "Proposed" until the owner accepts it says it is accepted.

## Alternative Approaches Considered

- **A header at each 404 site** instead of a layer: visible at each call site, but the next handler can miss
  it again, which is how this gap arose. Rejected by the owner.
- **The project's own chrome** for the offline page: the project failed to activate, so its configuration may
  not have loaded. Rejected.
- **`tower_http::SetResponseHeaderLayer::if_not_present`**: not conditional on status, and `cpe-server` does
  not depend on `tower-http`. `axum::middleware::map_response` needs no new dependency.
- **The cheapest shape for DEV-8027**, styling the plain page more richly with inline CSS and no file: does not
  give the chrome ADR-0007 asks for. Rejected.

## Technical Considerations

- **No reflection.** The offline page takes only `base`, the resolved built-in language and the appearance.
  The request path and query appear nowhere in it, as in the not-found page. The bare chrome has no language
  switcher; its one header control, the theme toggle, links to `{base.home()}?appearance=…`
  (`page.rs:764`), so nothing reflects the failed project's path. The page's language follows the
  `lang` cookie, `Accept-Language` or `?lang=` (`resolve_request_prefs`), as on the not-found page.
- **Robots.** `site_page` renders `Indexing::Indexable`. A 503 is not indexed by crawlers, and a hidden failed
  project's 503 still gets `X-Robots-Tag` from `robots_for_hidden_projects`, the outer layer. No change.
- **What the page loads.** `<base>/_static/…` (shared CSS, fonts, `cpe.js`, datastar) is served by the
  activated router whatever a project's state, so the page renders fully. The failed project's own
  `<base>/<id>/_static/…` would answer 503, and the page must not reference it: `site_page` already uses the
  base's static directory.
- **Headers.** The 503 keeps `Retry-After: 30` and `Cache-Control: no-store`. The CSP that `access-server`
  applies to CPE responses applies to it unchanged (`docs/src/cpe/operations.md`, line ~44); no inline script
  is added.
- **Layer order.** `map_response` sees the final response of every inner route, including the fallback's 404
  and the 503 (untouched: not a 404).
- **Security.** No new input is read; `security-reviewer` is bound to `areas/access/cpe/server/**`.

### Accessibility

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|-----------------|-------------------------|---------------|---------------------|--------------|---------------|
| Offline page (503) | `site_page` bare chrome + `render_notfound_shell` (`.notfound` anatomy), as CPE's not-found page | Skip link → header (brand, theme toggle) → `main#main` → "All projects" link → footer; same order as the not-found page | One `h1` (`UnavailableTitle`); `<title>` names the state; `html lang` is the resolved built-in language | n/a (static page) | none (full page load) |

## Implementation Phases

#### Phase 1: The offline page of a failed project (DEV-8027)

### dsp-repository

- [x] `chrome.rs`: add `UnavailableCode`, `UnavailableTitle`, `UnavailableMsg` with `en`, `de`, `fr`, `it` texts
- [x] `page.rs`: give `site_page` a `title` argument; the overview and `render_not_found_site` pass `SITE_TITLE`
- [x] `page.rs`: add `render_unavailable_site(base, lang, appearance)`
- [x] `chrome.rs` test (like `nf_code_has_em_dash_per_lang`): the three new strings are non-empty in every built-in language, and `UnavailableCode` starts with "503" in each
- [x] `page.rs` tests: the offline page has one `h1` with `UnavailableTitle`, a link to `base.home()`, the base's `_static` stylesheet and no `/<project id>/` URL, and its `<title>` equals `"<UnavailableTitle> — CPE"` in `en` and `de` (catches a regression to a project-scoped static path, a page that names the project, or a generic title)
- [x] `page.rs`: the existing string tests of `render_not_found_site` and `render_site_index` (including any `SITE_TITLE` assertion) stay green after the `site_page` signature change
- [x] `page.rs` tests: a snapshot of the offline page in `en` and one other language, accepted with `just snap-accept //areas/access/cpe/web:<target>`
- [x] `unavailable.rs`: `response_with(page)`; `response()` uses it; module and function docs say which page answers when
- [x] `router.rs` `fallback_handler`: a failed project's segment answers `unavailable::response_with(render_unavailable_site(..))`; doc comment updated
- [x] `activation.rs` test (fixture `served_unknown_and_failed`): `/outage/` and `/outage/any/path?x=1` answer 503 with `Retry-After`, `no-store` and the designed page, whose body holds neither `outage` nor `any/path` (catches reflection and a regression to the plain page)
- [x] `activation.rs` test: `/outage/?lang=de` renders the German texts (catches the extension reads left below the 503 branch)
- [x] `lib.rs` test `before_anything_is_loaded_every_path…` (~469): the pre-activation body holds neither `UnavailableTitle`'s text nor `notfound` (pins decision 3: the startup 503 stays the plain page)
- [x] `docs/adr/0007-…`: rewrite the sentence at ~176 ("The 503 page loads no file…") so it holds the pre-activation page only and says the offline project's page loads `<base>/_static/…`; say "in CPE's bare chrome" in the sentence at ~127 ("The page a project answers while offline is a designed page."); delete the *Not yet in code* line for DEV-8027 (~327). Present tense, no dated notes (`docs/adr/CLAUDE.md`); the commit body says what the record said before
- [x] `docs/src/cpe/architecture.md`: the `Failed` row and the line ~128 name the designed page
- [x] `areas/access/cpe/CONTEXT.md`: line ~270 ("the 503 page loads no file") and line ~318 updated to match, and line ~325 ("the offline page it designs is DEV-8027's") rewritten to say the offline page is in CPE's bare chrome; check `areas/access/CONTEXT.md` lines ~33 and ~37 and change them only if they describe the page
- [x] Run `just test`; it passes (Bazel reruns only what changed)
- [x] Commit `feat(cpe): show a designed page for a project that is offline (DEV-8027)`
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: Every 404 of a served project is not stored (DEV-8028, point 5)

### dsp-repository

- [x] `request.rs`: `no_store_on_not_found` (404 without `Cache-Control` → `no-store`; others untouched)
- [x] `activation.rs` `load_all`: add the layer innermost, directly after `router::build(...)` and before `robots_for_hidden_projects`, so it wraps every route and the fallback
- [x] `request.rs` unit test: a 404 that already carries `Cache-Control` keeps it unchanged, a 404 without one gets `no-store`, a 200 and a 503 are untouched
- [x] Tests over an activated CPE (fixture of `a_served_projects_404_is_not_stored_either`, or Incunabula's stand-ins where that fixture lacks the component): an unknown resource id (`PageStatus::NotFound` → 404), a fragment handler's 404 (one of the bare `StatusCode::NOT_FOUND` returns in `router.rs`'s facet, sort or search handlers), a missing `_assets` file (`assets.rs`), a missing `_static` file (`static_files.rs`) and a missing viewer asset (`serve_viewer_asset`) each answer 404 with `Cache-Control: no-store` (catches the layer being dropped or moved inside a sub-router). A case no fixture can reach is dropped, and the PR body says which
- [x] Test: a 200 static file keeps its own headers (`no-cache` + `ETag` for `cpe.js`, none for the others) and the 503 is unchanged (catches a layer that touches more than 404s)
- [x] `docs/src/cpe/operations.md` (~138-141) and `docs/src/cpe/architecture.md` (~101): every 404 of CPE carries `no-store`, not only the not-found page; ADR-0007 ~117-118 checked and made to say "every 404 of CPE"
- [x] Run `just test`; it passes (Bazel reruns only what changed)
- [x] Commit `fix(cpe): send no-store with every 404 of a served project (DEV-8028)`
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: Accept ADR-0013 (DEV-7802)

### dsp-incubator

- [x] Branch `feature/dev-7802-accept-adr-0013` from an up-to-date `origin/main`, in a separate worktree (the main checkout is on `main`)
- [x] ADR-0013's status line as in *Proposed Solution*
- [x] `cpe/docs/adr/README.md`: 0013's row reads `Accepted (2026-12-04)`
- [x] `cpe/CLAUDE.md` (~3754): "Its status stays 'Proposed' until the owner accepts it" becomes the accepted state with the date. The amendment's own sentence at ADR-0013 ~276 ("The status line stays 'Proposed'…") stays: it is part of a dated amendment, and the incubator's series keeps its history
- [x] `grep -n Proposed` over ADR-0013, its README row and `cpe/CLAUDE.md` finds only the status line's history clause ("Proposed 2026-09-25") and the amendment sentence at ~276
- [x] Commit `docs(cpe): accept ADR-0013, drafting projects against the vendored CPE (DEV-7802)` (the incubator squash-merges with a conventional PR title, as `git log origin/main` shows)
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Acceptance Criteria

- [x] A failed project's prefix answers 503 with `Retry-After: 30`, `Cache-Control: no-store`, and a page in CPE's bare chrome saying the project is temporarily unavailable, with a link to the overview and neither the project's name/id nor the cause in it.
- [x] Before activation, every CPE path still answers the plain 503 page that references no URL.
- [x] Every 404 of the activated CPE router carries `Cache-Control: no-store`; no 200 or 503 header changes.
- [x] ADR-0007 lists no *Not yet in code* line for DEV-8027, and its sentences about the 503 page and 404 caching match the code.
- [x] Keyboard-only: on the offline page, Tab reaches the skip link, the header controls, "All projects" and the footer in order, and the skip link moves focus to `main`.
- [x] ADR-0013 in dsp-incubator reads *Accepted (2026-12-04)*, in the record and in the index.
- [x] `just check` and `just test` pass in dsp-repository.

## Final verification (at the final review, not per phase)

- [x] `just check` and `just test` pass
- [x] `just test-e2e-cpe` passes
- [x] `eng:test-browser` (run with the agent-browser CLI): a local `access-server` with one project made to fail (a scratch copy of the stand-ins with a broken `config.kdl`); the offline page at desktop and 320 px, light and dark, matches CPE's not-found page in layout

## Dependencies & Risks

- The `site_page` signature change touches its two callers (the overview and the not-found page); their
  string tests in `page.rs` must stay green. The offline page's snapshot is the first of a bare-chrome page;
  `web/BUILD.bazel` already globs `src/snapshots/**`.
- The language of the offline page cannot be switched on the page: the bare chrome has no switcher. Accepted,
  as on the not-found page.
- The incubator's main checkout was mid-pull (LFS) when this plan was written; Phase 3 works in its own
  worktree from `origin/main`.
- The translations (de, fr, it) are written by the agent; the owner may reword them in review.

## Success Metrics

- No 404 of a served project without `Cache-Control` (the tests in Phase 2).
- The offline page renders with the shared stylesheet in the final browser check.

## References

- Linear: DEV-8027, DEV-8028 (point 5), DEV-7802; project *Harden the CPE engine*
- `docs/adr/0007-cpe-joins-the-access-area-as-its-second-capability.md`
- `areas/access/cpe/server/src/{unavailable.rs,router.rs,activation.rs,request.rs,lib.rs}`
- `areas/access/cpe/web/src/page.rs` (`render_not_found_site`, `site_page`)
- `areas/access/cpe/components/src/chrome.rs`, `component/resource_detail.rs` (`render_notfound_shell`)
- dsp-incubator `cpe/docs/adr/0013-…`, `cpe/docs/adr/README.md`
- Reviewers for this plan's diff: `eng:review:reference-reviewer`, `eng:review:security-reviewer`,
  `eng:review:ivan-reviewer`, `eng:review:accessibility-reviewer`, `eng:review:rust-reviewer`,
  `eng:review:maud-datastar-reviewer`
