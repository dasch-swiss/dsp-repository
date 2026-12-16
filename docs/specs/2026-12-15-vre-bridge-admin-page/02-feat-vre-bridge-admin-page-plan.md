---
title: "feat: VRE bridge, an admin page for DaSCH members"
type: feat
date: 2026-12-15
author: "Balduin Landolt"
status: reviewed(4)
linear: DEV-8575
linear_project: P-DEV-301
prd: 01-vre-bridge-admin-page-PRD.md
repositories:
  - name: dsp-repository
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/bridge-dashboard
  - name: ops-deploy
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/ops-deploy
---

# feat: VRE bridge, an admin page for DaSCH members

## Overview

`deposit-server` gains `/vre-bridge`, a page of the VRE bridge capability for every account in the `staff` group
(DaSCH members; RDU counts as Staff). It shows what each allowlisted project has online, the free space, what runs now
and a 30-day history; it refreshes one project on demand; and, where a deployment enables it, it changes the allowlist
for the running process. The PRD (`01-vre-bridge-admin-page-PRD.md`, owner-approved) is the source of truth for
behaviour; this plan decides mechanism, order and the points the PRD left open. Requirement ids (REQ-x, SR-n, AC n) refer
to the PRD and never appear in code comments (`CONVENTIONS.md` *Comments*), and neither do phase numbers.

**The look is the approved design.** The canvas <https://claude.ai/artifact/Ue5rSXyuFxkrGHDTpyysqE>, whose source
files are in `design/` beside this plan (one `.dc.html` per artboard, `canvas.json`, and `mosaic-tiles.css`, which
writes the shell and tiles out for the canvas only), is normative for what each page carries and how it looks; the
PRD's *Design* section lists the artboards and the points where the PRD reads them differently (`Refused`
superseded, no pending-removal line, the shell's status-page heading, the banner's difference list, and the least
text for states the design does not draw). The bridge is
its own product with its own header (P24); the pages carry no explanatory text beyond the design (P25). Before
writing a view, the executor opens the artboard it builds and matches its structure, labels and order; the design's
CSS classes are not copied: the views use Mosaic tiles and Tailwind utilities, and where a tile's look and the
canvas differ in detail (padding, borders), the tile wins.

**Ship shape.** Four stacked dsp-repository PRs on top of #701 (`gh stack`, see the `gh-stack` skill), plus one
ops-deploy PR. Ticket for all: DEV-8575.

| Layer | PR | Phases | PRD groups |
|---|---|---|---|
| 0 | #701 (in review, never changed here) | — | — |
| 1 | `feat(vre-bridge,…): a VRE bridge page for DaSCH members (DEV-8575)` | spec commit, 1–5 | A, B, E |
| 2 | `feat(vre-bridge,deposit-server): keep and show the bridge's history (DEV-8575)` | 6–7 | C, E |
| 3 | `feat(vre-bridge): refresh a project from the page, with replaced generations kept an hour (DEV-8575)` | 8–9 | D1, E |
| 4 | `feat(vre-bridge,deposit-server,mosaic): override the allowlist for the running process (DEV-8575)` | 10–12 | D2, E |
| — | ops-deploy: `feat(deposit): enable VRE bridge overrides on stage (DEV-8575)` | O | D2 (delivery) |

The owner allowed splitting layer 1 "if reviewers clearly gain"; this plan splits the history into its own layer
(Decision P1).

## Problem Statement / Motivation

Seeing or steering the bridge today needs server or Grafana access: the state is in gauges and log lines, a refresh on
demand is `docker exec … vre-bridge-refresh`, and the allowlist is an ops-deploy pull request. Nothing records what
happened beyond log retention, and nothing watches the `bridge` dataset's 10 GiB quota. Since #701 every DaSCH member
can sign in with Google into the `staff` group, which grants nothing yet. This page is Staff's first right.

## Proposed Solution

1. **Access groundwork** (Phases 1–3). `areas/deposit/ADR-0006` is split; the groups half becomes
   `areas/deposit/ADR-0007`. A new `vre-bridge-ports` crate declares the bridge's principal, authenticator and directory
   ports and the three capability functions; `identity-store` implements them. `vre-bridge-web` holds the views;
   `vre-bridge-server` gains routes, the extractor and `VreBridge::router`. `deposit-shell` renders the bridge's own
   header and minimal footer beside the editor's (P24), the two headers link to each other quietly, a Staff-only
   account's home becomes `/vre-bridge`, and `deposit-server` merges a third router.
2. **Status** (Phases 4–5): the six-column project table from tokens and the in-memory state the gauges read, what
   runs now, and one storage bar by `statvfs`, with the free space of every location also exported as a gauge.
3. **History** (Phases 6–7): `<EDITOR_DB_DIR>/vre-bridge.sqlite`, written by `vre-bridge-store` through a writer thread,
   fed by a `HistoryReport` beside `OtelReport`; the latest five on the status page, the rest on a History page,
   newest first, paged, filterable.
4. **Page refresh** (Phases 8–9): first the grace period in `vre-bridge-store` (replaced generations stay one hour,
   recorded by the bridge), then the `POST` that takes the lock without waiting and runs one forced refresh in a
   background task through `refresh_guarded`.
5. **Overrides** (Phases 10–12): clients for every fully configured server, one effective allowlist read everywhere,
   then the Overrides page, its confirmation and the banner behind `EDITOR_VRE_BRIDGE_OVERRIDES`.
6. **ops-deploy** (Phase O): the setting on stage, merged after a release with layer 4 reaches stage.

## Decisions taken without the owner

The owner was not available while this plan was written. Each decision names the options and the reason; none is
irreversible. A reviewer may overturn any of them before execution.

- **P1. Layer 1 is split; the history is layer 2.** Options: (a) one layer for A, B, C as the owner sketched; (b) history
  as a fourth PR on top, as the PRD's fallback; (c) history as layer 2, below the refresh. Chosen (c). The history is a
  new persistent store with migrations, a second writing process and a retention rule: a review concern of its own,
  apart from the access model and the status view. Below the refresh it lets Phases 9 and 12 write their entries in the
  same commit that adds the event, instead of a later layer reaching back into them. The cost: layers 3 and 4 depend on
  layer 2, so the PRD's "if the history is postponed" fallback is no longer free; the history stays optional at run
  time (`Option<History>`, no `EDITOR_DB_DIR`), and Phases 9 and 12 test both with and without it.
- **P2. rusqlite, synchronous, not sqlx.** The PRD appendix names `sqlx`; the repository has none. Identity and the
  editor use `rusqlite` 0.40 (`MODULE.bazel:199`, features `bundled`, `cache`, `chrono`, `hooks`). The history uses
  `rusqlite` without `deadpool-sqlite`: one writer thread owns a write connection, fed by a channel; every write
  (insert, update, `prune`, `close_interrupted`) runs in `BEGIN IMMEDIATE`, since a deferred transaction that upgrades
  to a write gets `SQLITE_BUSY` at once, without `busy_timeout`'s wait. Reads open a short-lived read-only connection
  in `spawn_blocking`, only after the writer has opened the file (WAL needs its `-shm` file), and are kept short so
  checkpoints are not starved. `vre-bridge-store` stays synchronous (its callers already run it in `spawn_blocking`); the rule in
  `areas/deposit/vre-bridge/CLAUDE.md` changes from "synchronous `std::fs`" to "synchronous: `std::fs` and the history's
  SQLite connection". Rejected: `deadpool-sqlite` (an async pool for one writer and rare reads), a `server`-side module
  (database code would sit in the entry crate, against ADR-0003's role split).
- **P3. One row per event; a page refresh and a nightly run are one row each, updated at their end.** Kinds, a fixed
  set: `refresh`, `refresh_refused`, `withdrawn`, `removal_failed`, `nightly_run`, `override`. A page refresh inserts its
  `refresh` row when it starts (no outcome) and updates it when it ends; a nightly run inserts its `nightly_run` row at
  the start and sets `ended_at` at the end. The operator's refresh and the nightly run's refreshes insert one finished
  `refresh` row at their end. An open row is one with `ended_at IS NULL`; a page row's end sets `ended_at` and
  `outcome` together. At start the bridge closes every open `refresh` row with trigger `page` and every open
  `nightly_run` row, each only when its `at` is before `started_before`, with outcome `interrupted` and reason `restart` (REQ-C.8,
  widened to nightly runs); the router is mounted before `start()`'s task runs, so a page row inserted in that gap is
  left open. Operator rows are never open, so the sweep cannot close a live one. The writer
  thread is fed asynchronously and hands back no row id, so an open row carries a key its caller generates (`event_key`,
  128 random bits as hex, `UNIQUE`); the end update addresses that key. The page refresh hands its key to the report:
  `RefreshReport` gains `event_key: Option<EventKey>`, and `HistoryReport` updates the open row when it is `Some` and
  inserts one finished `refresh` row when it is `None` (nightly and operator refreshes), so a page refresh never gets
  two rows. The sweep (`close_interrupted(started_before)`, `started_before` the instant `from_raw` built the bridge)
  runs only in the server's `start()` task, before and independent of its lock attempt (`start_work` returns early
  when the lock is held, and only this process writes page and nightly rows); it is not reachable from
  `operator_refresh`, so the operator's process never closes the server's live row. Triggers per kind: `refresh` its
  refresh's trigger; `refresh_refused` and `override` `page`; `withdrawn`, `removal_failed` and `nightly_run`
  `nightly`. `History::flush(bound)` waits until the channel is drained; tests use it, and the operator's process
  uses it with its 2 s bound. The writer thread's body runs inside `withheld` (the crate's panic rule).
- **P4. Free space is sampled, not read in a gauge callback.** `areas/deposit/vre-bridge/CLAUDE.md` says gauge
  callbacks never read the file system. A task (wrapped in `withhold`) samples `statvfs` for `sync`, `media` and the work
  directory every 60 s in `spawn_blocking` into the in-memory state; the gauge reads that. The page samples afresh when
  it renders (in `spawn_blocking`) and stores the result too. `statvfs` comes from `rustix` with its `fs` feature, a new
  `crate.spec` (it is in the lock only transitively; `nix` would also do, `rustix` is already the newer graph and has no
  `libc` FFI on Linux). Free is `f_bavail × f_frsize` (what an unprivileged process can use; `f_bfree` counts
  root-reserved blocks), total `f_blocks × f_frsize`, used = total − free. The page shows one bar (PRD REQ-B.3): for
  `sync` and `media`, one file system when their `st_dev` (`rustix::fs::stat`) and totals match, else the one with the
  smaller free fraction; `f_fsid` has no reliable meaning (rustix's own docs), least of all through virtiofs. The work
  directory is sampled for the gauge only. Low space tints the bar as a warning, never refuses a refresh: the dataset
  quota is the hard stop.
- **P5. The page reads tokens, never walks a generation.** `Subtrees::online` measures sizes by walking the generation,
  which REQ-B.5 forbids at render. A new `Subtrees::token_status(shortcode)` builds on the existing
  `Subtrees::read_tokens` (`store/src/lib.rs:129`, both `TokenState`s) and adds `online`'s "both valid and naming one
  generation" check, without its size walk. The page's size (`sync` plus `media`), last write ("Last updated") and
  last outcome come from the in-memory project state, which moves out of `OtelReport` into a `ProjectLedger` shared by
  `Active`, `OtelReport` and the page; `last_check` stays in it for the gauge, off the page.
  Today's `ProjectState` holds only `status` and `last_check`; the ledger's entry gains the last outcome and its reason,
  set by each refresh report. With a history,
  the last outcome after a restart comes from it (Phase 7); without, there is none until the next refresh and the
  row shows no failure line.
- **P6. The editor's `Menu` stays; its `Viewer` gains the quiet bridge link** (revised with the design; the earlier
  `Menu` struct with a `bridge` entry is dropped, since the bridge is no longer an editor menu entry, P24). `Menu`,
  `MenuRole` and `Menu::for_role` keep their shape and their three variants. `Viewer` gains `bridge_link: bool`; the
  editor's header renders the quiet **VRE Bridge** link to `/vre-bridge` on its right, before "Signed in as", set
  apart from the menu by a divider (`EditorHeader.dc.html`), when it is true. Its two constructors, editor-web
  `handlers/auth.rs`'s `Account::viewer` (:73) and identity-web `handlers/guard.rs`'s `SignedIn::viewer` (:39), set it
  from their own `groups.has(Group::Staff)`: a link, not a right; the right is the bridge's `may_see_bridge`. `Menu::home()` for `Staff`
  becomes `Home::BRIDGE` (`/vre-bridge`, "Go to the VRE Bridge"); `Home::START` stays for pages with no viewer. A
  depositor in `staff` keeps the depositor menu and gets the link.
- **P7. Root ADR-0003 keeps its decision; its two VRE bridge examples are corrected.** The PRD says ADR-0003 needs no
  change. Its decision does not change, but l.66-67 and l.157-159 name the VRE bridge as the example of a capability with
  no routes and no `web` crate (the second at l.158), which Phase 3 makes false; l.11 and l.84 stay true. Chosen: rewrite those two examples in Phase 3 (a fact, not a
  decision); rejected: leaving a false example in a live ADR.
- **P8. Routes** (revised with the design).
  - `GET /vre-bridge`: the status page (`Main.dc.html`), with the latest 5 history entries (Phase 7).
  - `GET /vre-bridge/history?project=<SC>&page=<n>`: the History page, 50 per page, newest first; ordering
    `(at DESC, id DESC)`; offset paging (30 days bound the volume). `project` must pass `is_shortcode` or the answer is
    404 (SR-5); a well-formed shortcode with no entries shows an empty list. Entries with no project are hidden while
    filtered. One pager link, "Older entries" to `page=n+1` (keeping `project`), rendered only when a row exists
    beyond this page; a `page` past the end shows an empty table and no link (the header's History entry leads back).
  - `POST /vre-bridge/projects/{shortcode}/refresh`; its `GET` answers 303 to `/vre-bridge`.
  - `GET /vre-bridge/overrides`: the Overrides page (`Overrides.dc.html`). `GET
    /vre-bridge/overrides/confirm?action=add|remove&shortcode=…&server=…`: validates and renders the confirmation
    (`ConfirmOverride.dc.html`); the page's one form sends `action=add`, and the confirm handler turns an add of a
    listed project into a server change (the confirmation's hidden `action` is then `server`), and an add that
    changes nothing (listed with that server) into a 303 to `/vre-bridge/overrides?notice=unchanged`. `POST
    /vre-bridge/overrides` applies `action=add|remove|server`; an applied delta answers 303 to `/vre-bridge/overrides`
    (the table and banner show it), one that by then changes nothing to `?notice=unchanged`. With overrides off, the
    override routes are not mounted and not in `route_paths()`, so every method answers the 404 page for every
    account kind, signed out included (no login redirect).
- **P9. Refusals** (revised with the design: no refusal is a page of its own). A route segment or `project` that is
  not a shortcode: 404 page. A refused refresh redirects (P10): a held lock or a well-formed shortcode not effectively
  allowlisted to the status page with a one-line notice, an inactive bridge to the status page, which is then the
  inactive page. Any override route on an inactive bridge: 303 to `/vre-bridge` (P29). Any other refused override
  (confirm `GET` or apply `POST`): the Overrides page re-rendered, status 409, the
  form keeping its values, a Danger alert stating the reason in one line above the table, and the field at fault
  (project or server) also carrying it through the tile's `.error()` when one is; an emptying change or a missing
  IIIF base has the alert only. The re-render happens at the request's URL; a reload of a `POST` resubmits, which the
  validation and CSRF make harmless (accepted). A refusal by group: 403 with `STAFF_ONLY` in the bridge's header. The
  CSRF layer keeps its own response. A `POST` without a live session redirects to `/login?next=/vre-bridge` (never to
  the `POST` path).
- **P10. The lock is taken in the request.** The refresh handler runs `Lock::try_acquire` in `spawn_blocking` before it
  answers, sets the "page refresh running" state, then spawns the task holding the lock and redirects. A reload therefore
  never shows idle before the task starts, and "lock held" is answered on the same request. REQ-D1.8's result "too soon"
  is dropped (REQ-D1.5 removes the interval; the PRD's list is superseded on that point, not a gap); results are
  `started`, `lock_held`, `not_allowlisted`, `inactive`. In the task the `Activity` guard is declared before the
  `Arc<Lock>`, so the lock drops first and the page never shows idle while the lock is still held. A started refresh
  answers 303 to `/vre-bridge`, where the running line and the **Refreshing** state are the confirmation
  (`Main.dc.html` after a click); there is no "started" notice. A refusal answers 303 to
  `/vre-bridge?notice=<n>&project=<SC>` with `n` from a fixed set, `lock_held` or `not_allowlisted`, and an inactive
  bridge 303 to `/vre-bridge` (P9). The Overrides page reads `notice=unchanged` alone. `notice` outside its page's set
  is ignored, and `project` is used only when it passes `is_shortcode` (SR-5), else the notice names no project. The
  notice is one line in an Info alert above the projects table: "Refresh of 0868 not started: a nightly run or
  another refresh is running." / "Refresh of 0868 not started: it is not on the allowlist." / on the Overrides page
  "Nothing changed."
- **P11. Grace record.** One instant, taken from the clock after the `sync` token's rename, is appended for every
  replaced generation to `<sync>/<SC>/.replaced`, then to `<media>/<SC>/.replaced`; a line, once written, is never
  rewritten (only dropped when its generation is deleted). A generation that no valid token names and that has no line,
  or whose line is unreadable or more than 5 minutes in the future, gets a line with `now` and is kept. Store functions
  take `now: DateTime<Utc>` as a parameter; no clock trait in the store. A recovery after a long outage therefore
  deletes nothing on its first pass (accepted; documented).
- **P12. Effective allowlist under a `Mutex`.** `Active` holds `overrides: Mutex<Overrides>` beside `Arc<Settings>`
  (no `arc-swap`, which is not in the lock). `Active::allowlist() -> Allowlist` returns a snapshot (a clone; the guard
  is never held across an `.await`; a poisoned lock is read through `PoisonError::into_inner`, since a panicking task is
  expected and handled); the nightly run takes one when it begins and owns it: `prepare`, `refresh_all` (whose
  `Waiting<'a>` borrows entries today from `self.settings.allowlist`) and `start_work` take the snapshot as a parameter
  instead of reading `self.shortcodes()` or the settings, so one run never sees two lists. A page refresh takes the
  entry at the request. A refresh in flight finishes with the entry it
  started with; a removal acts at the next nightly run. Each override `POST` is one delta (`add`, `remove`, `server`)
  applied under the mutex and validated against the current state at `POST` time; a repeated delta that changes nothing
  says so and is not recorded twice. The pure rules (shortcode form, server configured, IIIF base for a mapping, not
  empty) live in `vre-bridge-core` as `Allowlist::apply(&self, &Delta, &servers, ships_mapping)`; the IIIF rule is
  checked over the candidate list there, since `Settings::check_iiif_bases` reads the settings' own allowlist.
  `ships_mapping` reads the shipped inputs (`bridge.rs:409` passes a `symlink_metadata` closure), so the handler
  evaluates it in `spawn_blocking` for the delta's shortcode and every shortcode of the effective allowlist
  before it takes the mutex, and
  passes `apply` a closure over those answers: no file access under the mutex or on a runtime thread.
- **P13. `EDITOR_VRE_BRIDGE_OVERRIDES`**: `on`, compared case-insensitively, enables; unset or empty disables; any other
  value disables and logs a warning at start naming the variable. `vre-bridge-core` parses it, without logging, into
  on, off or unrecognised; `from_raw` in `vre-bridge-server` logs the warning for unrecognised.
- **P14. Unused servers.** Every server whose URL, key id and key file are all configured gets a client (REQ-D2.2). One
  the environment's allowlist does not name and whose key cannot be read or does not sign the probe is not offered and is
  logged at warning; it does not make the bridge inactive. A failing server the environment's allowlist names keeps
  today's behaviour (inactive).
- **P15. The banner's value.** A readonly, labelled `<textarea>` holding only the target `EDITOR_VRE_BRIDGE_ALLOWLIST`
  value (allowlist order, i.e. sorted by shortcode, as `Allowlist` keeps it), beside the Mosaic `copy_button`. The
  editor's CSP is `frame-ancestors 'none'` alone (`areas/deposit/server/src/router.rs:75`, pinned by the test at
  `:506`), so the tile's inline `onclick` runs; that test is the guard if a `script-src` is ever added. Mosaic's
  `textarea` has no read-only state today, so Phase 12 adds a `readonly()` setter to it, and a `label_hidden()`
  setter as `select` and `text_field` have, for the banner's `sr-only` label (extensions of an existing tile, with
  their tests and playground example); readonly, never `disabled`, so the value stays focusable and selectable.
  The banner (`Overrides.dc.html`, revised with the design) is a Warning alert of three parts and nothing else: one
  sentence, "This process runs a different allowlist than its environment (*differences*); a restart reverts it.",
  with the differences in a fixed vocabulary joined by "; ": "added SC from S", "removed SC", "SC: A › B" ("›",
  never "→"); the readonly textarea with **Copy**; and one line, "Set as `EDITOR_VRE_BRIDGE_ALLOWLIST` in
  ops-deploy's `deposit` stack: `host_vars/deposit-stage-01.yml` or `host_vars/deposit-prod-01.yml`." The host
  variable `VRE_BRIDGE_ALLOWLIST` and `deposit.yml` go to `operations.md`, not the page. It shows on the Status,
  History and Overrides pages and never on the confirmation (P27); an inactive bridge has no overrides, so no banner. A net-zero
  sequence shows no banner.
- **P16. Override confirmation** (revised with the design): `h1` the question ("Add 0854 from rdu-31?", "Move 0868 to
  rdu-31?", "Remove 0803?"), one sentence of effect ending "; a restart reverts it.", then **Confirm** (Primary for an
  add or a move, Danger for a removal, as `identity-web`'s `confirm_removal` does) and a **Cancel** link to
  `/vre-bridge/overrides`. No `impact_card`, no banner. The sentence branches on the project's state, in one sentence
  each: an add or move of a project that is online, "The next nightly run fetches 0868 from rdu-31 and replaces what is
  online; a restart reverts it."; of one that is not, "… fetches 0868 from rdu-31 and puts it online; …"; a removal,
  "The next nightly run takes 0803 offline and later deletes its data; a restart reverts it." While a nightly run runs,
  "The next nightly run" stays true (the running one read its list when it began, P12).
- **P17. The refresh counter gains `trigger`.** `vre_bridge.refresh.outcomes` gets attribute `trigger` (`nightly`,
  `page`, `operator`) from the fixed set (REQ-E.1). The VRE Bridge dashboard's queries and operations.md's Suggested
  alerts are checked to sum over it; operator refreshes export no metrics (no-op meter), unchanged.
- **P18. `last_check` from the history** counts outcomes `refreshed` and `unchanged` only, as `track_refresh` does today.
- **P19. eng.yaml.** A binding for `areas/deposit/vre-bridge/**` (conventions `areas/deposit/vre-bridge/CLAUDE.md`,
  reviewer `eng:review:security-reviewer`), added in Phase 3 through `/eng:eng-yaml`, since the bridge now has routes.
- **P20. Commits.** The owner's rule overrides `docs/src/git-conventions.md`'s "split by component": one commit per
  independent slice, carrying its code, tests and docs across every component it touches, scopes comma-separated. Each
  phase below is one slice and one commit unless it says otherwise.
- **P21. No `start` trigger.** REQ-C.2 lists `start` among the triggers, but the start-time work (`Active::start_work`,
  `bridge.rs:326`) only sweeps, recovers and reports what is online: it refreshes nothing and removes nothing, so no
  entry would carry it. `Trigger` is `Nightly`, `Page`, `Operator`, and the schema's `CHECK` names those three; a
  later start-time event adds the value with a migration.
- **P22. A nightly run that meets a page refresh waits.** The nightly run already waits for the lock, retrying every
  second (`nightly.rs` `lock_waiting`). `Activity::Nightly` is set only once the run holds the lock, so while it waits
  the page shows the page refresh; the `nightly_run` row is inserted when the run passes its date check, which comes
  after the lock is held, never while it waits. A drop guard on the open row sets `ended_at` (outcome `interrupted`)
  on every early return or panic after the insert, not only at the run's normal end. The same holds when an
  operator's refresh holds the lock.
- **P23. The bridge always has a router.** `serve.rs` builds the bridge in `spawn_blocking`; if that task fails (a
  panic in `from_raw`), `deposit-server` uses a new `VreBridge::inactive(Inactive)` constructor with a new
  `Inactive::NotBuilt` variant (displayed "the VRE bridge could not be built"; `Inactive` is at `bridge.rs:34`), so `/vre-bridge` still renders
  and a Staff-only account's redirect never lands on a 404 (REQ-A.7).

### Decisions taken when folding in the approved design (2026-12-15)

The owner approved the design and the PRD's *Decided* 11–17; these settle what those left to the plan. P6, P8, P9,
P10, P15 and P16 above were revised in place to match.

- **P24. The bridge's header is a second header in `deposit-shell`, not a shell of the bridge's own.** Options: (a) a
  bridge shell in `vre-bridge-web` that reuses `deposit-shell`'s document, footer and status pages; (b) one
  parameterised `view::page` taking a product (every editor and identity caller changes its call); (c) a second entry
  point beside `view::page` in `deposit-shell`. Chosen (c), the least scope that keeps the area's one copy
  (`areas/deposit/ADR-0004` rejects one shell per capability: two headers drifting with no test). `deposit-shell`
  gains, indicatively:
  - `view::bridge_page(title, traceparent, css_href, viewer: Option<BridgeViewer<'_>>, content) -> Markup`; it and
    `view::page` render through one private document function (the `<head>`, the skip link, `main id="main"`, the two
    scripts), so the document stays one copy and only the header and footer differ.
  - `BridgeViewer<'a> { name: &'a str, path: &'a str, nav: &'a [(&'a str, &'a str)], editor_link: bool }`. The bridge
    passes its own navigation (Status `/vre-bridge`, History `/vre-bridge/history`, Overrides
    `/vre-bridge/overrides` when on), so the shell names no bridge route beyond `/vre-bridge` (the editor's cross-link
    and `Home::BRIDGE`). An empty `nav` renders no `<nav>` (the 403 page, `Forbidden.dc.html`).
  - `components::bridge_header(Option<BridgeViewer>)` (`Main.dc.html`): one link to `/vre-bridge` holding
    the logo (`alt="DaSCH logo"`) and **DaSCH VRE Bridge**, named by its content, as the artboards have it, `nav aria-label="VRE bridge"` with
    `aria-current="page"` on exactly one entry, the one whose href is the longest `is_current` match (plain
    `is_current` is prefix-based, so `/vre-bridge` would also match every History and Overrides path), then on the right the quiet **Metadata Editor** link to
    `/projects` when `editor_link`, the name alone (no "Signed in as"), and the same Sign out form as the editor's
    header. `is_current` and the sign-out form are shared with `header`, not copied.
  - `components::minimal_footer()`: one light row, the three legal links on the left and "Version …" on the right,
    sharing `LEGAL_LINKS` and `VERSION` with `footer`, which the editor keeps.
  - The quiet link's look, the editor's and the bridge's alike: a plain text link in `text-neutral-600`, hover
    `text-neutral-900` and underline, the focus outline every link has; in the editor's header set apart from the
    menu by a right border (`EditorHeader.dc.html`).
  Titles: each bridge caller passes "<page> — DaSCH VRE Bridge", as editor callers append " — DaSCH Metadata Editor".
  Status pages inside the bridge (403 for a depositor-only account, the bridge's own 404s) are the shell's
  `forbidden`/`not_found` bodies inside `bridge_page`; an unrouted path under `/vre-bridge` keeps `deposit-server`'s
  fallback 404 in the editor's header (accepted: it is not a bridge route). Rejected (a): the document head, skip link
  and footer would be copied or `deposit-shell` would expose its internals piecemeal; rejected (b): it changes every
  editor and identity call site for a choice only the bridge makes.
- **P25. Only what the design shows.** The status page: the `h1` **Status**; one summary row (the state "Active", the
  next run "Next run 2026-12-16 06:00 UTC" with the configured zone's time in `title`, the storage bar); the running
  line (Info alert) while `Activity` is not `Idle`; the refusal notice (P10); the banner (P15); the **Projects** table
  (P26); **Recent activity** with the latest five entries and "All history". Nothing else: no nightly-run record date,
  no generation, T, token server, last check, per-location sizes or free-space table. The pending-removal line
  under the projects table stays, as the Main and Refreshing artboards show it (owner, after Phase 3; it was
  dropped here before), so Phase 4 adds `Subtrees::pending_removal` beside `token_status`. The
  ledger keeps `last_check` for the gauge and the per-location sizes for `vre_bridge.project.online_size`.
- **P26. The projects table** (`Main.dc.html`, `Refreshing.dc.html`): six columns, Project (`th scope="row"`, mono),
  Server (the effective allowlist's), State, Last updated, Size, and an unlabeled actions column (`sr-only`
  "Actions"). State is a dot-and-word marker (green **Online**, grey **Offline**, primary **Refreshing**, danger-text
  **Unreadable**), its word carrying the meaning, with one danger line beneath for a failed or refused last outcome
  ("Last refresh failed: unreachable", "Last refresh refused: public guard") from the outcome's reason in the
  history's vocabulary (P28). Last updated is the ledger's last write, relative ("4 hours ago", "3 days ago") against
  the bridge's `Clock`, inside a `span title="2026-12-15 06:05 UTC"`; "Never" muted when there is none. Size is `sync`
  plus `media`, in binary units ("2.24 GiB", "252 MiB"), "None" muted when nothing is online, "Not measured" muted
  when unknown. The dot, the storage bar (a `div role="img"` with `aria-label="3.8 GiB of 10 GiB used"` and an inner
  bar whose width is an inline style, which the CSP allows: `router.rs:75`) and the row layout are `vre-bridge-web`
  markup with Tailwind utilities, not new Mosaic tiles; a second user lifts them into Mosaic with
  `/add-mosaic-component`. The tables are Mosaic `table` tiles with `.align_middle()`.
- **P27. The banner skips the confirmation only.** Every other bridge page a Staff account sees renders it
  (PRD REQ-D2.7, *Decided* 16).
- **P28. The history's vocabulary** (`History.dc.html`), one function from a row to its phrase, used by the status
  page's recent entries and the History page alike: `refresh` by outcome, "Refreshed", "Unchanged", "Refresh failed:
  <reason>", "Refresh refused: <reason>", "Refresh running" (open page row), "Refresh interrupted by a restart";
  `refresh_refused` "Refresh not started: lock held" (or "…: not on the allowlist"); `withdrawn` "Removed from the
  Access Area"; `removal_failed` "Removal failed: <reason>"; `nightly_run` "Nightly run, 9 min" (duration rounded
  to minutes; "Nightly run running" while open, "Nightly run interrupted by a restart"); `override` "Override: added
  from rdu-31", "Override: removed from the allowlist", "Override: stage › rdu-31". Failures, refusals and
  interruptions are in the danger colour. By: the member's name through the `Directory`, "A removed account" for an
  id it omits, "Name unavailable" when it fails; "Nightly run" for trigger `nightly`, "Operator" for `operator`.
  Project: mono, blank for a row with none. When: "2026-12-15 09:58", UTC, muted, in a column headed "When (UTC)".
- **P29. The inactive page** (`Inactive.dc.html`): `h1` "The bridge is inactive", the reason verbatim in small mono
  beneath, and a "View history" link to `/vre-bridge/history`; no summary row, no table, no recent entries. Title
  "Status — DaSCH VRE Bridge"; header and navigation as on every bridge page, except that an inactive bridge has no
  **Overrides** entry: every override route answers an inactive bridge with 303 to `/vre-bridge` (REQ-D2.9).
- **P29a. No history** (`EDITOR_DB_DIR` unset, or the file unusable): the History entry and the "View history" link
  stay; the History page renders its `h1` and, in place of the filter and table, one muted line ("History
  unavailable." or "No history is kept: `EDITOR_DB_DIR` is unset."), as the status page does in place of **Recent
  activity**.
- **P29b. The bridge's status pages.** The 403 and the bridge's own 404s (a malformed shortcode or `project`) render
  in `bridge_page` with the shell's bodies, titled "No access — DaSCH VRE Bridge" and "Not found — DaSCH VRE
  Bridge", their home link the viewer's (`Home::BRIDGE` for a Staff-only account, `Home::PROJECTS` for one with
  editor access), and no banner.
- **P30. The Overrides page** (`Overrides.dc.html`): `h1` **Overrides**, the banner (when the lists differ), an
  **Allowlist** table (Project, Server, an unlabeled column with "added" or "was rdu-31" muted, and a Danger
  **Remove** button per row, `aria-label="Remove 0803"`, in a `form method="get"` to the confirm route), then one
  `form method="get"` to the confirm route: Project (Mosaic `text_field`, placeholder "0000"; the
  canvas's mono font is dropped, the tile has no class setter), Server (Mosaic
  `select` over the configured servers, P14), and a Primary **Add or move** submit. The project field is free text
  (any well-formed shortcode can be added), validated at the confirm `GET`.

## Alternative Approaches Considered

- **Bridge pages in `editor-web`.** Rejected by the owner (PRD *Decided* 1): the page belongs to the bridge; ADR-0003
  puts routes in the entry crate.
- **Reusing `editor_ports::Actor`.** Rejected: ADR-0003's consumer-defined ports; the bridge declares its own principal,
  and identity implements it a second time (small duplication, no cross-capability edge).
- **A history in the `bridge` dataset or a subtree.** Rejected by REQ-C.1: the stand-ins are read by another host.
- **Gauge callback calling `statvfs`.** Rejected (P4): the callback runs on the exporter's thread and the crate's rule
  forbids it.
- **`Subtrees::online` at render.** Rejected (P5): it walks generations.
- **Minimum interval between refreshes.** Rejected by the owner (PRD *Decided* 5); the grace period removes the race.
- **Cheapest shape: status only, no history, no overrides.** The owner decided all three groups; the history is
  separable by the PRD; here it is its own layer for review, but layers 3 and 4 write history entries on top of it
  (P1), so holding it back means removing those writes from Phases 9 and 12 and restacking.
- **Design system.** The owner approved a Claude Design canvas (`design/`, Overview). The pages use Mosaic tiles
  (table, alert, button, link, text field, select, textarea, `copy_button`) and the shell; the state dot and the
  storage bar are local markup (P26); no new tile, one extension of an existing one (`textarea` gains `readonly()`,
  P15). An unavailable Refresh button and a pager link with no target are not rendered, rather than
  `aria-disabled`, the button tile's `.disabled()` (a boolean `disabled`, which takes it out of the tab order) or the
  link tile's `.disabled()`: the running line says why. A second use of the banner's textarea-plus-copy pattern would
  lift it into Mosaic with `/add-mosaic-component`.
- **The bridge as an editor menu entry** (the first plan's P6). Superseded by the owner (PRD *Decided* 11): the
  bridge is its own product with its own header (P24).

## Technical Considerations

**Crate placement** (ADR-0003; `check-capability-deps.sh` picks the new crates up by directory, so it needs no edit,
and `check-views-no-axum.sh` lists only the `web` crates that hold handlers, which `vre-bridge-web` does not, so the
PRD's scope note for it needs no change either;
`ports` may take no `@crates//:` dependency, `web` beside a `server` bans database crates and web frameworks):

| Crate | New / changed | Holds |
|---|---|---|
| `vre-bridge-ports` (`ports/`, new) | new | `Group`, `Groups` (bitset, `Display` as `editor_ports::Groups`), `Principal { account_id, display_name, groups, signed_out_at }`, `Authenticator`, `Directory`, `PortFuture`, `Unavailable`; `may_see_bridge`, `may_refresh`, `may_override` (each `groups.has(Group::Staff)`); `has_editor_access` (`Depositor` or `Rdu`; the bridge header's link, Phase 3) |
| `vre-bridge-web` (`web/`, new) | new | views over `deposit-shell` (`bridge_page`) and `mosaic-tiles`: status, history, overrides and confirmation pages, banner |
| `vre-bridge-server` | changed | `VreBridge::router`, `VreBridge::route_paths`, handlers, the `Staff` extractor, `ProjectLedger`, sampler, page refresh, overrides |
| `vre-bridge-core` | changed | `Allowlist::apply`, `Delta`, override rules, `RawSettings.overrides`, `parse_servers` for every configured server |
| `vre-bridge-store` | changed | `token_status`, `free_space`, the grace record, `History` (rusqlite) |
| `identity-store` | changed | `LiveBridgeAuthenticator`, `LiveBridgeDirectory` (deps: `vre-bridge-ports`) |
| `deposit-shell` | changed | `bridge_page`, `BridgeViewer`, `bridge_header`, `minimal_footer` (P24); `Viewer::bridge_link` and the editor header's quiet link (P6); `Home::BRIDGE`, `STAFF_ONLY`, new `NOT_FOR_STAFF` text |
| `editor-web`, `identity-web` | changed | `bridge_link` on their `Viewer`, `/` redirect, staff page removed, Staff tests |
| editor stylesheet | changed | `areas/deposit/editor/style/main.css` gains `@source '../../vre-bridge/web/**/*.rs'`, and the CSS target in `areas/deposit/editor/BUILD.bazel` (beside `//areas/deposit/shell:tailwind_sources`, :33) gains `//areas/deposit/vre-bridge/web:tailwind_sources`, so the bridge's Tailwind classes are built; `vre-bridge-server` emits no class of its own (Phase 3) |
| `deposit-server` | changed | builds the bridge before `build_app`, third router, `page_url`, history path, `EDITOR_VRE_BRIDGE_OVERRIDES` |

Visibility: `vre-bridge-ports` grants `vre-bridge-server`, `vre-bridge-web`, `identity-store` (+ its test-support
target) and `//areas/deposit/server:__pkg__`; `vre-bridge-web` grants `vre-bridge-server` alone (its
`tailwind_sources` filegroup grants `//areas/deposit/editor:__pkg__`). `deposit-shell` (`areas/deposit/shell/BUILD.bazel:22`)
and `mosaic_tiles` (`modules/mosaic/tiles/BUILD.bazel:10`) gain `//areas/deposit/vre-bridge/web:__pkg__`, and
`deposit-shell` also `//areas/deposit/vre-bridge/server:__pkg__` (the extractor renders the 403 through it).

**Ports** (indicative, mirroring `editor-ports`; `std` only):

```rust
pub trait Authenticator: Send + Sync {
    fn authenticate<'a>(&'a self, cookie_headers: &'a [&'a str], now: SystemTime) -> PortFuture<'a, Option<Principal>>;
}
pub trait Directory: Send + Sync {
    fn display_names<'a>(&'a self, account_ids: &'a [String]) -> PortFuture<'a, Result<Vec<(String, String)>, Unavailable>>;
}
#[must_use] pub fn may_see_bridge(groups: Groups) -> bool { groups.has(Group::Staff) }
```

`LiveBridgeAuthenticator` hands over every group, `staff` included for RDU, as `LiveAuthenticator` does; the rule stays
in `identity_core::records::Groups::has`.

**Facade and assembly.** `VreBridge::router(&self, BridgeWeb { authenticator, directory, css_href }) -> axum::Router`
works for an inactive bridge too (REQ-A.10). `serve.rs` builds the bridge (still after `init_otel`, still in
`spawn_blocking`) before `build_app`, keeps it, passes its router as `build_app(identity, editor, bridge, css_href,
public_dir)`, merged in `build_router` beside `editor.merge(identity)` (before the body limit, OTel layers and
`keep_callback_query_out_of_spans`), then calls `start()`. Today `serve.rs` builds the bridge after `build_app`
(`serve.rs:118` then `:126`) and only logs a failed build; a failed build now yields an inactive bridge (P23). `page_url::route_paths` and `cross_capability::header_menu`
chain `vre_bridge_server::route_paths()`.

**What runs now.** `Active` holds `activity: Mutex<Activity>`, `Activity::{Idle, Nightly { project: Option<String> },
Page { project, account_id, started_at }}`, set by the nightly run (per project, once it holds the lock: P22) and the
page refresh, reset when they end (also on panic, by a drop guard). While `Activity` is not `Idle`, no row has a
Refresh button (the lock is one for all projects), the running project's state reads **Refreshing**, and the running
line says what runs and that Refresh is available again when it ends: "Refreshing 0803 since 10:42 UTC (Lea Meier).
Refresh is available again when it ends." or "Nightly run since 06:00 UTC, now at 0803. Refresh is available again
when it ends." (`Refreshing.dc.html`). An operator's refresh in another process is invisible until its history row; a
`POST` meanwhile gets the "lock held" notice (P10).

**History schema** (`store/src/history/migrations/0001_history.sql`, `STRICT`): table `events(id INTEGER PRIMARY KEY,
event_key TEXT UNIQUE, at TEXT NOT NULL, ended_at TEXT, kind TEXT NOT NULL CHECK (kind IN (…)), trigger TEXT CHECK
(trigger IN ('nightly', 'page', 'operator')), project TEXT, server TEXT, outcome TEXT, reason TEXT, duration_ms INTEGER, dump_bytes
INTEGER, unpacked_bytes INTEGER, snapshot_bytes INTEGER, media_bytes INTEGER, account_id TEXT, detail TEXT)`, indexes on
`(at)` and `(project, at)`. `detail` holds an override's delta in a fixed form (`add 0803=stage`). Forward-only
migrations by `PRAGMA user_version` in `BEGIN IMMEDIATE`, `MIGRATIONS` and `MERGED` SHA-256 pins as identity's
`schema.rs`. Opened with `busy_timeout` 2 s set first, then `journal_mode=WAL`, then the migrations (two processes may
open at once, and the switch to WAL takes a lock; identity sets them the other way round, with one process);
`foreign_keys` irrelevant. Readers open `SQLITE_OPEN_READ_ONLY`, and none is opened when the writer failed to open
(the page then says "history unavailable"). The `History` handle lives on `VreBridge` beside, not inside, `Active`,
so an inactive bridge still shows its history (REQ-A.10); a `NotBuilt` bridge (P23) has none and says so. A database whose `user_version` is newer
than the binary knows is "history unavailable", never migrated back. The operator's process migrates forward too (same
code, idempotent under `BEGIN IMMEDIATE`). The writer thread drops an entry it cannot write after logging once per
failure kind; nothing waits on it except the operator's process, which flushes with a 2 s bound before exit and keeps
its exit status.

**Grace record format.** `<subtree>/<SC>/.replaced`: lines `<generation> <RFC 3339 UTC instant>`, rewritten whole by a
temp file `.replaced.tmp` and `rename` (names that `delete_temp_tokens` and `delete_generations_except` ignore; readers
open only `.ready` and token-named generations, verified: `shared_stand_in::known_projects`, `read_token`,
`sync-store`'s `location_present` lists the root only). `GenerationWriter::commit(self, token, now_after_rename: impl
FnOnce() -> DateTime<Utc>)` and `Subtrees::recover(…, now)` take the time; the closure form lets the test observe that the
instant is taken after the `sync` rename.

**Observability.** New log events carry `auth.subject` and `auth.groups` (as `Groups` displays), never an address.
Page refresh request: info, `project`, `vre_bridge.trigger = "page"`, `auth.subject`, `vre_bridge.result`. The `refresh
ended` line gains `vre_bridge.trigger`. New gauges `vre_bridge.location.free` and `vre_bridge.location.size` (total),
unit `By`, attribute `location` = `sync`|`media`|`work` (the same attribute name `vre_bridge.project.online_size`
uses); the total makes the "under 20 % free" alert computable from the metrics alone. Override change: info, `vre_bridge.override.action`, `project`, `server`, `auth.subject`.

**Security.** Every state-changing route is `POST` under `csrf::require_same_origin` (assembled in `build_app`); the
bridge's route test asserts each `GET` changes nothing. No key material, key path, token or dump value on a page:
server ids and base URLs only; the `Inactive` reason verbatim (already key-free). Shortcodes in routes pass
`is_shortcode` before any file access. Every spawned task wrapped in `withhold`.

### Accessibility

Revised with the design (P24–P30); the artboard named in each row is the look.

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|---|---|---|---|---|---|
| Bridge header (`Main.dc.html`) | `deposit-shell` `bridge_header` (P24) | Skip link, the brand link, Status, History, Overrides (when on), **Metadata Editor** (when shown), Sign out | One `header` banner; `nav aria-label="VRE bridge"`; `aria-current="page"` on exactly one entry (P24); one brand link (logo and title) named by its content | Overrides entry rendered only with overrides on; **Metadata Editor** only with `has_editor_access`; no `nav` on the 403 page | None |
| Editor header's **VRE Bridge** link (`EditorHeader.dc.html`) | `deposit-shell` `header` (P6) | After the menu entries, before Sign out | Link named "VRE Bridge"; no `aria-current` (it leaves the editor) | Rendered only when `Viewer::bridge_link` | None |
| Summary row (state, next run, storage bar) | `vre-bridge-web` markup (P25, P26) | Not focusable | `h1` "Status"; the next run's local time in `title` (hover only: the UTC time is the information, the local time a convenience); the bar `role="img"` named "3.8 GiB of 10 GiB used", the same text visible beside it | Warning tint under 20 % free; "Storage unreadable" in text when `statvfs` fails | None; full page load |
| Running line, refusal notice | Mosaic `alert` (Info), first after the summary row | Not focusable; no focus move | Text | Running line while `Activity` is not `Idle`; notice only from `?notice=` (P10) | None relied on: page-load messages read from the top |
| Projects table | Mosaic `table` tile, `.align_middle()`; `th scope="row"` for the project | The scroll region is one tab stop (the tile's `tabindex="0"`, `role="region"`), then the rows' Refresh buttons | Caption "Projects" (`sr-only`), the `h2` "Projects" above; column headers, the last `sr-only` "Actions"; state by its word, the dot decorative (`aria-hidden`); exact time in `title` beside the relative one | n/a | None |
| Refresh button (per row) | Mosaic `button` (Secondary, Compact, Submit) in a `form method="post"` | In row order | Visible "Refresh", name "Refresh 0803" through `.aria_label()` (contains the visible text, WCAG 2.5.3) | Not rendered while anything runs or while the bridge is inactive; the running line says why | None; the redirected page shows the running line or the notice |
| Recent activity / History table | Mosaic `table` tile | One tab stop each | Caption "Recent activity" / "History"; `h2` "Recent activity" with the link "All history" beside it; four column headers, the first "When (UTC)" | Failures in the danger colour and in words ("Refresh failed: …"), never colour alone | None |
| History filter and pager (`History.dc.html`) | `form method="get"` with Mosaic `select` (`.label_hidden()`; the tile has no compact size) and a Secondary Compact **Filter** `button`, beside the `h1`; pager one Mosaic `link` "Older entries" inside `nav aria-label="History pages"` | Select, Filter, table region, Older entries | `select` labelled "Project" (`sr-only` label), first option "All projects" (empty value), then the effective allowlist's shortcodes and every other project the history holds, sorted; `h1` "History" or "History: 0803" | The link rendered only when older entries exist | None |
| Inactive page (`Inactive.dc.html`) | shell page | Header, then "View history" | `h1` "The bridge is inactive"; reason as text | n/a | None |
| 403 (`Forbidden.dc.html`) | shell `forbidden` body in `bridge_page` | Header, home link | The shell's heading and `STAFF_ONLY`; home link "Go to your projects" for a depositor-only account | No `nav` | None |
| Overrides page (`Overrides.dc.html`) | Mosaic `table` ("Allowlist"), Danger Compact **Remove** buttons in `form method="get"`; the add-or-move `form method="get"` with Mosaic `text_field` (Project) and `select` (Server), Primary **Add or move** | Banner textarea and Copy, table region, each Remove, Project, Server, Add or move | Remove named "Remove 0803"; visible labels "Project" and "Server"; a re-render's reason in the Danger alert (P9) and on the field at fault through the tile's `.error()` (it wires `aria-describedby`, `aria-invalid` and its live region), that field `autofocus`ed | Not reachable with overrides off (404) | The tile's error live region |
| Override confirmation (`ConfirmOverride.dc.html`) | plain paragraph; Submit **Confirm** in `form method="post"` (Primary, Danger for a removal), Mosaic `link` **Cancel** | Confirm, Cancel | `h1` the question; distinct `<title>` "Confirm override — DaSCH VRE Bridge" | No banner (P27) | None |
| Drift banner | Mosaic `alert` (Warning: the member must act in ops-deploy), Mosaic `textarea` with `readonly()` (P15), `sr-only` label "Target value of EDITOR_VRE_BRIDGE_ALLOWLIST", Mosaic `copy_button` | Textarea, then Copy | Label via `label for`; copy result to the copy button's `aria-live` node | Textarea readonly and focusable, never disabled | Copy result via the tile's live region |
| 403 / 404 home link | shell status pages | Unchanged | Staff-only: "Go to the VRE Bridge" | n/a | None |

Contrast pairs to measure on the rendered page: the quiet links (`text-neutral-600` on white, both headers), the
muted cells (`text-neutral-600` on the page background), the danger lines (`text-danger-700`), the state dots against
the background (3:1, SC 1.4.11, though the word carries the state), the storage bar's fill and warning fill against
its track, the alert texts (Info, Warning, Danger), the readonly textarea's text and border, the Refresh and Remove
buttons' text and focus rings, and the minimal footer's links. The skip link and `main` landmark come from the shell's
document function (P24) and are kept. When the views build bodies for `alert` or `table`, inner markup is bound to a
`let` first (Mosaic's `CLAUDE.md`: `maudfmt` skips `html!` blocks nested as arguments), and a `@match` scrutinee is
bound with `@let` first (maudfmt rewrites it otherwise and `clippy::blocks_in_conditions` fails; dasch-specs learning
`maudfmt-adoption-no-check-mode-and-clippy-gotchas`). Titles, all through `bridge_page` with " — DaSCH VRE Bridge":
"Status" (the inactive page too), "History" (filtered: "History: 0803"), "Overrides", "Confirm override"; a 409
re-render keeps its page's title. Reflow: every bridge page at 320 px and 400 % zoom: tables scroll inside their own
container, the header wraps (navigation on its own row), nothing else scrolls horizontally.

## Implementation Phases

Common to every phase:

- Read first: `CLAUDE.md`, `CONVENTIONS.md`, `docs/src/git-conventions.md`, `ARCH-MAP.md` (the entries the phase
  touches), the `CONTEXT.md` and `CLAUDE.md` of every capability touched, `docs/adr/CLAUDE.md` before touching an ADR.
  The bridge's record is written `areas/deposit/ADR-0005` (root ADR-0005 is another record).
- Shell rules for every agent (a command guard enforces them): one plain command per Bash call; no `cd … &&`, no
  `$(…)`, no `<(…)`, no heredoc chained with other commands, no path variables; absolute paths. Under Nix prefix
  `nix develop --command`; otherwise the toolchain is on `PATH`.
- Tests first (CLAUDE.md): each phase lists its tests before the code that makes them pass. Test names
  `test_{what}_{condition}_{expected}`.
- While iterating: `bazel test //<package>/...` for the packages changed. Before each commit: `just test` (the
  declared test command; Bazel's cache keeps it cheap) and `just check`. The E2E suites and browser checks run in the
  final review, not per phase.
- One commit per phase (P20), subject `type(scopes): … (DEV-8575)`, body written for the agent that reads it later.
  `just commit-lint <layer's parent branch>` before pushing a layer.
- `ARCH-MAP.md` changes go through `/dune:dune-map` in the phase that changes the topology.
- Reviewers (from `eng.yaml` plus this change's risk): `eng:review:reference-reviewer` and
  `eng:review:security-reviewer` on every phase; `eng:review:rust-reviewer` and `eng:review:consistency-reviewer` on
  every code phase; `eng:review:accessibility-reviewer`, `eng:review:ivan-reviewer` and
  `eng:review:maud-datastar-reviewer` on phases that change markup or routes (3, 4, 5, 7, 9, 12);
  `eng:review:observability-reviewer` on 5, 6, 9, 12; `eng:review:devops-reviewer` where `BUILD.bazel`, `MODULE.bazel`
  or ops-deploy changes (2, 3, 5, 6, O); `dune:dune-reviewer` on 2, 3, 6.

**Stack assembly.** Layer 1's branch is this branch, `worktree-bridge-dashboard` (it carries the spec commit on #701's
head), renamed `feature/dev-8575-vre-bridge-page`; layers 2–4 are `feature/dev-8575-vre-bridge-history`,
`feature/dev-8575-vre-bridge-page-refresh`, `feature/dev-8575-vre-bridge-overrides`. `gh stack init
feature/dev-8569-editor-dasch-members-sign-in-with-google` adopts #701 as the base without changing it, `gh stack add`
each layer in order. Phases run in order; a layer's PR is opened as a draft assigned to Balduin when its last phase's
review is done. If #701 changes under review, the stack is restacked onto its new head. Phase O runs whenever a track is
free.

---

#### Phase 1: Access is group membership, in its own record

Layer 1. Commit `docs(identity,editor): record access as group membership in areas/deposit/ADR-0007 (DEV-8575)`.

### dsp-repository

- [x] The spec commit lands first on the branch: `docs(docs): specify and plan the VRE bridge admin page (DEV-8575)`
  (already made when this plan was written; verify it is the branch's first commit above #701).
- [x] `areas/deposit/docs/adr/0006-dasch-members-sign-in-with-google.md`: H1 *DaSCH members sign in to the editor with
  Google*; keeps the method, the two domain gates, matching by verified address, the library, edu-ID as successor, the
  sign-in Considered Options and `Enforced by:` lines (`test_admit_*`, the flow tests, the consent screen).
- [x] New `areas/deposit/docs/adr/0007-access-is-group-membership.md`: groups say who people are (`depositor`, `staff`,
  `rdu`, any combination); `rdu` counts as `staff` by `Groups::has`; rights are asked per group through one function per
  capability; Staff grants nothing yet beyond `/` and `/logout` (Phase 3 rewrites this clause). Considered Options:
  *deferred* roles beside groups (what brings them back), rejected one role per account, rejected a stored `staff` row
  for RDU, chosen group membership. `Enforced by:` `test_groups_has_rdu_always_counts_as_staff`, the `user_groups` schema
  tests, `test_every_editor_route_refuses_a_staff_session_with_the_403_page`, identity's twin.
- [x] Citations moved, each checked for which half it cites: `ARCH-MAP.md:537` → 0007; `ARCH-MAP.md:1989`, `:2044` stay
  0006; `docs/src/editor/architecture.md:113` split into both; `docs/src/repo_structure.md:7` split into both;
  `docs/src/decisions.md:72` retitled, a 0007 row added; `docs/src/editor/authentication.md` Authorization section cites
  0007; `areas/deposit/identity/CONTEXT.md` **Staff** term cites 0007. Sign-in citations that stay 0006:
  `areas/deposit/identity/CONTEXT.md:45`, `docs/src/editor/authentication.md:3`, `:15`, `:143`,
  `docs/src/editor/google-oauth-client.md:4`. No blind replace: "ADR-0006" also names root ADR-0006 and dsp-cli's
  ADR-0006 (e.g. `docs/adr/CLAUDE.md:5`, `docs/src/decisions.md:33`, `ARCH-MAP.md:2019`, `check-adr-refs.sh:14`),
  which stay untouched.
- [x] `.github/scripts/check-adr-refs.sh` passes (it runs in `just check`).
- [x] Run `just check`; it passes.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: The bridge's ports and identity's adapters

Layer 1. Commit `feat(vre-bridge,identity): declare who is asking the VRE bridge, implemented by identity (DEV-8575)`.

### dsp-repository

- [x] Table test in `vre-bridge-ports`: `may_see_bridge`, `may_refresh`, `may_override` over all eight combinations of
  `depositor`, `staff`, `rdu`, the two with `rdu` but not `staff` included although identity never hands them over (RDU
  always comes with `staff`): yes exactly when `staff` is held (AC 3). Catches: a right granted to a depositor-only account or keyed on `rdu`.
- [x] Test: `Groups` displays as `editor_ports::Groups` does (`staff+rdu`, empty for none). Catches: log form drift.
- [x] `areas/deposit/vre-bridge/ports/` crate (`BUILD.bazel`, `src/lib.rs`, `fake.rs` behind a `test-support` feature
  with `FakeAuthenticator`, `FakeDirectory`), `std` only, visibility per *Technical Considerations*.
- [x] Tests in `identity-store`: `LiveBridgeAuthenticator` returns the principal for a live session with every group
  (an RDU account carries `staff`), `None` for no, expired or ended session, and touches the idle timer as
  `LiveAuthenticator` does; `LiveBridgeDirectory` returns names for known ids and omits a removed one.
- [x] `identity-store` `live.rs` (or `live_bridge.rs`): both adapters, re-exported in `lib.rs`; `BUILD.bazel` deps on
  `vre-bridge-ports` for `identity_store` and `identity_store_test_support`.
- [x] `areas/deposit/identity/CLAUDE.md`: the two adapters in "Where identity lives".
- [x] `areas/deposit/vre-bridge/CLAUDE.md`: six crates; `ports`' role and ban (no `@crates`).
- [x] `ARCH-MAP.md` via `/dune:dune-map`: `vre-bridge-ports`, `identity-store → vre-bridge-ports`.
- [x] `docs/src/repo_structure.md`: the crate row.
- [x] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [x] Run `just check`; it passes.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: A bridge page that DaSCH members reach

Layer 1. Commit `feat(vre-bridge,deposit-shell,editor,identity,deposit-server): give DaSCH members a VRE bridge page
(DEV-8575)`. The bridge gets its own header and footer (P24), the two headers link to each other (P6), and the status
page shows its summary row without the storage bar (the state and the next nightly run, P25) or, inactive, the
inactive page (P29); Phase 4 adds the projects, Phase 5 the bar, Phase 7 the recent entries. Artboards:
`Main.dc.html` (header, summary row), `Inactive.dc.html`, `Forbidden.dc.html`, `EditorHeader.dc.html`.

### dsp-repository

- [x] `vre-bridge-server` route-table test: every route in `route_paths()` has an expectation for each account kind
  (Staff only, RDU, depositor in `staff`, depositor only, signed out); a route without one fails the test (AC 2,
  REQ-A.8). Expectations: the first three 200 (or the route's own answer), depositor only 403 with `STAFF_ONLY` in
  the bridge's header with no `nav`, signed out 303 to `/login?next=<path>` for `GET`.
- [x] Test: each `POST` route's `GET` changes nothing and answers 303 to `/vre-bridge`, or its own page where the path
  has one (`/vre-bridge/overrides`, Phase 12) (SR-2); the table grows with later phases' routes. Each nav href the
  bridge passes to `BridgeViewer` is in `route_paths()`.
- [x] Test: a refusal logs `auth.subject` and `auth.groups`, no address (capturing subscriber; a canary account address
  `canary-addr@example.invalid` must appear nowhere).
- [x] Test (`Main.dc.html`): an active bridge's status page has the title "Status — DaSCH VRE Bridge", one `h1`
  "Status", the bridge's header (**DaSCH VRE Bridge**, Status with `aria-current="page"`, the account's name, Sign
  out; History joins the navigation in Phase 7, with its route), the text "DaSCH Metadata Editor" nowhere on the
  page; the minimal footer; the summary row's "Active" and "Next run … UTC".
- [x] Test (`Main.dc.html`, `Forbidden.dc.html`): the **Metadata Editor** link (to `/projects`) is in the bridge's header
  for an RDU and a depositor-in-`staff` session and absent for a Staff-only one; `has_editor_access` decides it.
- [x] `vre-bridge-ports` test: `has_editor_access` over all eight combinations of groups: yes exactly with `depositor`
  or `rdu` (beside Phase 2's table test, AC 3).
- [x] Test (`Inactive.dc.html`, P29): with an inactive bridge (`NotConfigured`, and `Invalid` naming the variable) the
  page answers 200 with the title "Status — DaSCH VRE Bridge", one `h1` "The bridge is inactive", the reason, no
  summary row and no project table (REQ-A.10; the "View history" link comes with the History page in Phase 7). With an `Invalid` reason over settings
  whose key id, key file path and a token are canaries, none of them appears in the page (SR-4).
- [x] `deposit-shell` tests: `bridge_page` renders the bridge's header and the minimal footer, one `header`, the skip
  link first and targeting `main`, the given nav with `aria-current` on exactly one entry (Status on `/vre-bridge`, History on `/vre-bridge/history`,
  Overrides on `/vre-bridge/overrides/confirm`: the longest match, P24), no `nav` for an empty list, and the
  **Metadata Editor** link only for `editor_link` (a depositor-only account's 403 carries it, with no `nav`,
  `Forbidden.dc.html`; the bridge's 403 and 404 follow P29b); `page` still renders the editor's header and footer (its existing
  tests stay green); both share one document function (the `<head>` assertions of `view.rs`'s tests run over both).
  The editor `header` renders the quiet **VRE Bridge** link to `/vre-bridge` after the menu and before "Signed in as"
  exactly when `bridge_link` is true, for each `Menu`; `Menu::home()` is `Home::BRIDGE` for `Staff` and
  `Home::PROJECTS` otherwise; `Home::START` for no viewer (AC 1, AC 4). The bridge's document has at most one
  `nav` (the minimal footer has none), so `the_two_nav_landmarks_are_told_apart_by_name` stays the editor's alone.
- [x] `editor-web` and `identity-web` tests: an account in `staff` (Staff only, RDU, depositor in `staff`) gets the
  **VRE Bridge** link on their pages, a depositor-only account does not; the menu entries are unchanged (AC 1).
- [x] `vre-bridge-server` test: the next nightly run shows in UTC, with the configured time zone's time in the
  `title`, from the schedule's own computation (`schedule.rs`), with a fixed `FakeClock` on the day of a DST change
  (REQ-B.4).
- [x] `editor-web` `shell.rs` tests: `/` answers Staff only with 303 to `/vre-bridge`, RDU and depositor (also depositor
  in `staff`) with 303 to `/projects`, no session with 303 to `/login` (AC 4); replaces
  `test_root_staff_renders_the_staff_page` (`shell.rs:207`).
- [x] `editor-web` and `identity-web` Staff tests (`routes.rs:215`, identity `routes.rs:145`; their `NOT_FOR_STAFF`
  assertions at editor `routes.rs:261`, identity `routes.rs:179`, and `deposit-server` `router.rs:252`): the 403 for a
  Staff-only session carries the new `NOT_FOR_STAFF` text and links `/vre-bridge` (both routes tests assert
  `<a href="/"` today); `test_editor_status_pages_link_staff_to_the_start_and_others_to_projects`
  (`shell.rs:222`) updated.
- [x] `deposit-server` `router.rs` tests: a Staff-only session gets `/vre-bridge` 200 through `build_app`, a
  depositor-only session 403 (REQ-A.8); `test_root_answers_each_role_through_the_live_session` expects the redirect;
  `cross_capability::header_menu` chains the bridge's route paths and checks the cross-links' hrefs (`/vre-bridge`
  from the editor's header, `/projects` from the bridge's) beside the menu hrefs.
- [x] `deposit-shell` (P24, P6): `view::bridge_page`, `BridgeViewer`, the shared private document function,
  `components::bridge_header`, `components::minimal_footer`; `Viewer::bridge_link` and its link in `header`;
  `Menu::home()` for `Staff` → `Home::BRIDGE` (`/vre-bridge`, "Go to the VRE Bridge"); `STAFF_ONLY = "This page is
  available to DaSCH members only."`, `NOT_FOR_STAFF = "This page is not available to a DaSCH member account."`;
  the `lib.rs` module doc's list of route literals gains `/vre-bridge`. `Menu`, `MenuRole` and `Menu::for_role` keep
  their shape; `test_header_staff_menu_renders_no_entries_and_skips_count` (`header.rs:166`) stays.
- [x] `editor-web` `handlers/auth.rs` (`Account::viewer`, :73) and `identity-web` `handlers/guard.rs`
  (`SignedIn::viewer`, :39): set `bridge_link` from `groups.has(Group::Staff)`; every test constructor of `Viewer`
  (`view.rs`, `header.rs`) follows. The `NOT_FOR_STAFF` uses (editor `handlers/projects.rs:120`, `handlers/auth.rs:131`,
  identity `handlers/guard.rs:92`) keep the constant, whose text changes.
- [x] `editor-web`: `shell::root` redirects Staff only; `pages/staff.rs` deleted.
- [x] `vre-bridge-ports`: `has_editor_access(groups)` (`Depositor` or `Rdu`), documented as the bridge header's link,
  not a right.
- [x] `areas/deposit/vre-bridge/web/` crate: `status::page(...) -> Markup` for active (summary row) and inactive (P29),
  over `deposit_shell::view::bridge_page` and Mosaic tiles, and the bridge's nav list (Status; History from
  Phase 7, Overrides from Phase 12); no axum (enforced by `check-capability-deps.sh`); a `tailwind_sources` filegroup.
- [x] Stylesheet: `areas/deposit/editor/style/main.css` gains `@source '../../vre-bridge/web/**/*.rs'` and
  `areas/deposit/editor/BUILD.bazel`'s CSS target the `//areas/deposit/vre-bridge/web:tailwind_sources` filegroup;
  `deposit-shell` and `mosaic_tiles` visibility grant `//areas/deposit/vre-bridge/web:__pkg__`, `deposit-shell` also
  `//areas/deposit/vre-bridge/server:__pkg__` (*Technical Considerations*). `just css-editor` builds; a class used
  only in `vre-bridge-web` is in `app.css` (nothing else checks `@source` coverage). The lists of covered crates
  follow: `main.css`'s header comment (l.4-8, 29-31), `tools/tailwind/defs.bzl:39`, `docs/src/editor/rendering.md`,
  `docs/src/editor/architecture.md`, `docs/src/bazel.md`.
- [x] `areas/deposit/vre-bridge/ports/BUILD.bazel`: both targets grant `//areas/deposit/vre-bridge/web:__pkg__` now that
  the package exists (deferred from Phase 2, which granted only existing packages), and the bridge's `CLAUDE.md` and
  `ARCH-MAP.md` name the grant; `areas/deposit/docs/adr/0004-…` l.22 ("there is no `vre-bridge-web`") corrected.
- [x] `vre-bridge-server`: `web.rs` (or `routes.rs`) with `VreBridge::router`, `VreBridge::route_paths`, the `Staff`
  extractor (no session → `login_url(Some(path))` for `GET`, `/login?next=/vre-bridge` for `POST`; capability `no` → 403
  with `STAFF_ONLY` in `bridge_page`, its `Home` `Home::PROJECTS` for an account with editor access, and a refusal
  log), the status handler; BUILD deps `axum`, `maud`, `vre-bridge-ports`, `vre-bridge-web`, `deposit-shell`.
- [x] `deposit-server` test: a bridge whose build task fails still serves `/vre-bridge` as an inactive page (P23). Seam:
  the fallback is a function of the build task's `JoinError` result (e.g. `bridge_or_inactive(Result<VreBridge,
  JoinError>) -> VreBridge`), tested with a `spawn_blocking` closure that panics; `VreBridge::inactive` and
  `Inactive::NotBuilt` are added in `vre-bridge-server`, and `from_raw`'s exhaustive log `match` on `Inactive`
  (`bridge.rs:100-106`) gains its arm.
- [x] `deposit-server` test: `/vre-bridge` goes through `page_url`'s normalisation and the OTel layers (its span
  carries the normalised route), pinning the merge order of REQ-A.9.
- [x] `deposit-server`: build the bridge before `build_app` and keep it, an inactive one if the build task fails
  (P23); `build_app`/`build_router` take the bridge's router (its callers follow: `serve.rs:118`, `router.rs:160`,
  `:169`, `:489`, `:522`, `test_support.rs:103`, `router_google_tests.rs:23`); `page_url.rs` chains its paths; `BUILD.bazel` adds `vre-bridge-ports`; `serve.rs` passes
  `LiveBridgeAuthenticator`, `LiveBridgeDirectory`, `css_href`.
- [x] `areas/deposit/docs/adr/0007-…`: Staff's first right, the VRE bridge page whole (actions included); `Enforced by:`
  gains the bridge's route test.
- [x] `areas/deposit/docs/adr/0005-…`: "The bridge has no routes and no `web` crate" rewritten to the shape (views in
  `vre-bridge-web`, routes in `vre-bridge-server` behind the facade, its own `ports` crate, its own header from
  `deposit-shell`); `Enforced by:` gains the route test and the `ports`/`web` visibility.
- [x] `areas/deposit/docs/adr/0004-…` shell bullet: `deposit-shell` renders the editor's and the bridge's header and
  footer, one copy for the area, and names `/vre-bridge` as a literal (PRD *Decisions to record*).
- [x] Root `docs/adr/0003-one-modulith-per-area.md`: the VRE bridge examples at l.66-67 and l.158 corrected (P7);
  the corrected text names the `Staff` extractor's place (`vre-bridge-server`, behind the facade, since the bridge's
  `web` crate holds views only), so the consumer-builds-its-extractor rule reads as kept.
- [x] Docs: `areas/deposit/identity/CONTEXT.md` **Staff** (grants the bridge page); `areas/deposit/editor/CLAUDE.md`;
  `docs/src/editor/authentication.md` Authorization (Staff row, `/` redirect, staff page gone, Staff's `Home`, the
  **VRE Bridge** link); `docs/src/editor/routing.md` (the root's answers); `areas/deposit/server/CLAUDE.md` (a third
  router, bridge built before `build_app`); `areas/deposit/vre-bridge/CLAUDE.md` (seven crates, `web`'s role, the
  page's routes, its own header; "`vre-bridge-server` is the only crate that links the other four" recounted, as
  in `ARCH-MAP.md` and `server/BUILD.bazel`'s comment, now that it links `vre-bridge-ports` and `vre-bridge-web`);
  `areas/deposit/vre-bridge/CONTEXT.md` (**account group**, never "group" alone); `docs/src/vre-bridge/operations.md`
  ("It has no routes" goes; a *The page* section: who, where, its own header).
- [x] `ARCH-MAP.md` via `/dune:dune-map`: `vre-bridge-web`, the bridge's routes, `deposit-server → vre-bridge-ports`,
  the shell's bridge header and cross-links, `STAFF_ONLY`.
- [x] `eng.yaml` via `/eng:eng-yaml`: the `areas/deposit/vre-bridge/**` binding (P19).
- [x] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [x] Run `just check`; it passes.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: Project status on the page

Layer 1. Commit `feat(vre-bridge): show each allowlisted project's state (DEV-8575)`. Artboards: `Main.dc.html`,
`Refreshing.dc.html` (the projects table, the running line; P25, P26).

### dsp-repository

- [x] Store test: `Subtrees::token_status` over a fixture reads `Valid`/`Missing`/`Broken` per subtree and never walks a
  generation. `read_tokens` already `stat`s the named generation directory (`token_state`, `store/src/lib.rs:179`: a
  missing one is `Broken(MissingGeneration)`), which REQ-B.5 allows; so the fixture creates the named generation
  directories empty, the project reads online, and the return type carries no sizes, so nothing measures them. A
  token naming a missing generation reads as broken, as `online` reads it.
- [x] Server test over a fixture with one project online, one offline, one whose last refresh failed (the ledger holds
  `Failed(Unreachable)`), and one shortcode directory not allowlisted: the table has the six columns in order (Project,
  Server, State, Last updated, Size, `sr-only` Actions) and one row per allowlisted project in allowlist order;
  **Online** and **Offline** by `token_status`; the failure as one line "Last refresh failed: unreachable" under the
  state; the non-allowlisted directory has no row and appears only in the muted pending-removal line under the
  table, "0854 is no longer allowlisted; its data is being removed." (AC 5; the line as the Main and Refreshing
  artboards show it, kept by the owner where P25 and the PRD's REQ-B.2 drop it).
- [x] Server test: Last updated is relative to the `FakeClock` ("4 hours ago", "3 days ago") with the exact UTC time in
  `title`, "Never" without a last write; Size is `sync` plus `media` in binary units, "None" with nothing online, "Not
  measured" when the ledger has no sizes (P26). Unit tests for the two formatters (relative time across the minute,
  hour and day boundaries; bytes across KiB, MiB, GiB).
- [x] Server test: rendering while the test holds the lock succeeds and writes no file (directory listings before and
  after equal) (AC 5, REQ-B.5).
- [x] Server test: an unreadable token shows that project's state as **Unreadable** and the rest renders (AC 6).
- [x] Server test: with a nightly run mid-way (gated `FakeClock`), the running line names the run and its current
  project, that project's state reads **Refreshing**, and no row has a Refresh button; idle, there is no running line
  (`Activity`). (The Refresh button itself arrives in Phase 9; until then the actions column is empty.)
- [x] Server test: the page shows none of the generation, T, the token's server, last check, per-location sizes or
  the nightly-run record's date (P25: a canary generation id and the record's date string appear nowhere).
- [x] `vre-bridge-store`: `token_status` (over `read_tokens`, P5), synchronous; the server calls it in
  `spawn_blocking`. `pending_removal(allowlisted)`, the shortcode directories of either root the allowlist does
  not name (the two roots listed, nothing below them), for the pending-removal line the artboards show.
- [x] `vre-bridge-server`: `ProjectLedger` (the map moved out of `OtelReport`, P5, its entry gaining the last outcome
  and reason), shared by `OtelReport` and the page; `Activity` set (once the lock is held, P22) and reset by the
  nightly run with a drop guard.
- [x] `vre-bridge-web`: the projects table (P26), the running line, the pending-removal line under the table (one
  muted line per project, as `Main.dc.html` shows it), the outcome phrase for the failure line (the refresh half of
  P28's vocabulary, which Phase 7 extends).
- [x] `areas/deposit/vre-bridge/CONTEXT.md`: **Shipped inputs** and **Refusal** corrected (a missing project directory
  ships nothing; only a missing or non-directory inputs root fails, reason `inputs`).
- [x] `docs/src/vre-bridge/operations.md` *The page*: what the table shows and where each column comes from, and what
  is deliberately not on the page (where to find it: gauges, logs).
- [x] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [x] Run `just check`; it passes.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 5: Free space on the page and as a gauge

Layer 1. Commit `feat(vre-bridge): show and export the free space of the bridge's locations (DEV-8575)`.

### dsp-repository

- [x] Store test: `free_space(path)` returns free (`f_bavail`) and total bytes and the device id (`st_dev`) for a temp
  directory (P4); a missing path is an error, not a panic.
- [x] Server test (`Main.dc.html`, `Refreshing.dc.html`, P4): the summary row has one storage bar, `role="img"` named
  "*used* of *total* used" with the same text beside it; `sync` and `media` on one file system give one bar; on two,
  the bar is the one with the smaller free fraction; the work directory is not on the page; under 20 % free the bar
  carries the warning tint; a `sync` or `media` location that cannot be read (a path that does not exist, not a
  permission trick a root runner ignores) shows "Storage unreadable" in place of the bar while the rest renders
  (AC 6).
- [x] Server test: the sampler task updates the ledger and the gauges (free and size) report one point each per location with attribute
  `location` from the fixed set (AC 7); the gauge callback reads memory only (a location deleted after sampling still
  reports the sampled value).
- [x] `MODULE.bazel`: `crate.spec` for `rustix` with `features = ["fs"]`; `just repin`; lockfiles regenerated, never
  hand-merged. Check that the alias builds, not `@crates//...` (learning
  `crates-hub-aliases-are-manual-wildcard-builds-nothing`): `bazel build @crates//:rustix` and with
  `--platforms=//platforms:linux_x86_64_musl`.
- [x] `vre-bridge-store` `free_space`.
- [x] `vre-bridge-server` sampler (60 s, `withhold`, `spawn_blocking`) over `sync`,
  `media` and the work directory, `vre_bridge.location.free` and `vre_bridge.location.size` gauges in
  `OtelReport::new`'s style.
- [x] `vre-bridge-web` the storage bar in the summary row (P26).
- [x] `docs/src/vre-bridge/operations.md`: Metrics table rows, a Suggested alert (free under 20 % of size for 15 min).
- [x] `grafana-dashboards/vre-bridge/`: unchanged (PRD non-goal); the README names the new metric for a later panel.
- [x] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [x] Run `just check`; it passes.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 6: The bridge keeps a history

Layer 2. Commit `feat(vre-bridge,deposit-server): keep a 30-day history of the bridge's runs and refreshes (DEV-8575)`.

### dsp-repository

- [x] Schema tests (as identity's `schema.rs`): migrations apply to an empty database; idempotent on re-run; the open
  applies exactly the outstanding ones; `test_merged_migrations_are_never_edited` pins 0001's SHA-256; a database at a
  newer `user_version` is refused as unavailable (REQ-C.10).
- [x] Store tests: append and read back each kind; `prune(now)` deletes rows older than 30 days and keeps the rest;
  `close_interrupted(started_before)` closes open `page` refresh and `nightly_run` rows only, with outcome `interrupted`,
  reason `restart` (P3, REQ-C.8), and leaves an open `page` refresh row and an open `nightly_run` row that began after
  `started_before` open; an open row's end
  update by its `event_key` closes exactly that row; `flush` returns once every sent entry is written.
- [x] Store test: two connections from two threads (standing in for two processes) both open a fresh file at once
  (`busy_timeout` before `journal_mode`, P2's schema paragraph) and both write under WAL; a writer blocked past
  `busy_timeout` drops its entry and logs, no panic.
- [x] Server test (P3): with an open `page` refresh row, `operator_refresh` runs on a second bridge over the same file
  and the row stays open; a bridge started while the lock is held still closes rows older than its `from_raw`.
- [x] Server tests (each event of REQ-C.2 appends one row with its trigger; AC 8): a nightly run's refresh
  (`nightly`), a withdrawal, a failed removal, a nightly run's start and end, each with P3's trigger for its kind; the
  account id is absent for these. A nightly run that returns early after its row is inserted still sets `ended_at`.
- [x] Server test: entries older than 30 days are gone after a nightly run (AC 9).
- [x] Server test: `last_check` after a rebuilt bridge comes from the history when later than the token's write time
  (AC 9, REQ-C.9, P18).
- [x] Server test: with the history file unusable (a directory where `vre-bridge.sqlite` should be, which fails as
  root too, unlike a mode-`0500` directory), a nightly run's refreshes go on, the page says the history is unavailable
  (AC 10). The same fixture in a `deposit-server` router test shows the app still serving (AC 10's last clause).
- [x] `deposit-server` test (`tests/vre_bridge.rs`): the operator's refresh appends one row with trigger `operator`, no
  account id, and its exit status is unchanged with the file locked by another connection (AC 9, REQ-C.2a).
- [x] `deposit-server` test: with `EDITOR_DB_DIR` unset no file is created and the page says there is no history
  (REQ-C.7).
- [x] `RefreshReport` gains `trigger: Trigger` (`Nightly`, `Page`, `Operator`; P21) and `event_key: Option<EventKey>`
  (P3; `None` until Phase 9's page refresh sets it); `refresh_guarded` and `Refresher::refresh` take the trigger as a
  parameter, never derived from `operator`, which a page refresh also sets (Phase 9); `LogReport`'s `refresh ended`
  line carries `vre_bridge.trigger`; `OtelReport` adds the `trigger` attribute to `vre_bridge.refresh.outcomes` (P17);
  the dashboard JSON's queries and operations.md's Suggested alerts checked to sum over it.
- [x] `vre-bridge-store` `history` module: schema, migrations in `store/src/history/migrations/`, `compile_data`, the
  writer thread and channel (every write in `BEGIN IMMEDIATE`, P2), `event_key` and `flush` (P3), `prune`,
  `close_interrupted`, reads; BUILD deps `rusqlite` (dev: `sha2`).
- [x] `vre-bridge-server`: `HistoryReport` composed with `OtelReport` (a `Reports` fan-out), nightly start/end rows,
  removal rows, the start-time sweep (in `start()`'s task before the lock attempt, P3) and `last_check` seeding
  before `report_online`, prune at the nightly run's start; the `History` handle on `VreBridge`, outside `Active`.
- [x] `vre-bridge-web`: one muted line on the status page, where Phase 7 puts **Recent activity**, stating the
  history's state ("History unavailable.", "No history is kept: `EDITOR_DB_DIR` is unset."), so this phase's AC 10
  and REQ-C.7 tests have text to assert; Phase 7 shows the entries in its place when there is a history.
- [x] `VreBridge::from_raw(raw, meter, history: Option<PathBuf>)`; `deposit-server` `serve.rs:126`, `cli.rs:98` and the
  `config.rs` test (`:1414`) pass `<EDITOR_DB_DIR>/vre-bridge.sqlite` or `None`; the bridge's own callers follow
  (`bridge_tests.rs:20`, `report_tests.rs:143`, `tests/refresh_0803.rs:136`) and the test constructor
  `VreBridge::with_parts` (`bridge.rs:114`) takes an `Option<History>` too; the operator's process
  flushes the writer with a 2 s bound.
- [x] Root `docs/adr/0001-bazel-builds-the-monorepo.md`: its "`rusqlite` 0.38 pin" corrected to 0.40, as
  `MODULE.bazel:199` pins it (a fact, read by whoever adds the next SQLite user).
- [x] `areas/deposit/vre-bridge/CLAUDE.md`: the store's rule now "synchronous: `std::fs` and the history's SQLite
  connection" (P2); the history in *Reporting*.
- [x] `areas/deposit/vre-bridge/CONTEXT.md`: **History**, **Trigger**.
- [x] `areas/deposit/docs/adr/0005-…`: "the Ready tokens are the bridge's only state … lock file and the date of its
  last nightly run" gains the history file, its 30 days and why (account ids); Considered Options gains Grafana as the
  page's source (rejected).
- [x] `docs/src/vre-bridge/operations.md`: the history file, its retention, the operator's refresh writing to it,
  "unavailable" and what to do.
- [x] `ARCH-MAP.md` via `/dune:dune-map`: the bridge's durable state gains `vre-bridge.sqlite`.
- [x] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [x] Run `just check`; it passes.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 7: The history on the page

Layer 2. Commit `feat(vre-bridge): show the bridge's history, paged and filterable by project (DEV-8575)`. Artboards:
`History.dc.html` (the History page), `Main.dc.html` (**Recent activity**).

### dsp-repository

- [x] Server test (`Main.dc.html`): the status page's **Recent activity** shows the latest 5 entries newest first in
  the four columns, with "All history" linking `/vre-bridge/history`; fewer than 5 show as many; none shows an empty
  table (REQ-B.4a).
- [x] Server test (`History.dc.html`, P8): `/vre-bridge/history` shows 50 per page in the four columns (When (UTC),
  Project, What happened, By) with stable order; "Older entries" links `page=2` exactly when a 51st entry exists and
  keeps `project`; the last page and a page past the end show no pager link (a page past the end an empty table);
  `project=0803` filters, hides project-less rows and makes the `h1` "History: 0803" and the title "History: 0803 —
  DaSCH VRE Bridge"; a malformed `project` is 404; the filter offers "All projects", the effective allowlist and the
  history's other projects (a withdrawn project stays filterable), with the current filter selected (REQ-C.4).
- [x] Unit test for P28's vocabulary: every kind, outcome and trigger the schema admits maps to its phrase and its
  colour (danger for failures, refusals and interruptions), and the By column to name, "Nightly run" or "Operator";
  a test over the schema's `CHECK` lists fails when a kind or outcome has no phrase.
- [x] Server test: names come through the `Directory` port; an id the directory omits shows "A removed account"; a
  directory that fails shows "Name unavailable" in those rows and renders the rest (REQ-C.3).
- [x] Server test: after a rebuilt bridge with a history, the status page's failure line comes from the history's last
  outcome (P5).
- [x] Server test: an inactive bridge with a history serves the History page with its entries, and its status page
  gains the "View history" link to it (REQ-A.10, P29).
- [x] Server test (P29a): with no history (`EDITOR_DB_DIR` unset, and the unusable-file fixture of Phase 6) the History
  entry stays in the header and `/vre-bridge/history` answers 200 with its `h1` and the one muted line in place of the
  filter and table (REQ-C.6, REQ-C.7). With this phase, PRD AC 1's header (Status and History) and AC 4's inactive
  page (with its history link) are complete; layer 1 ships Status alone.
- [x] Server test: the titles "History — DaSCH VRE Bridge" and, filtered, "History: 0803 — DaSCH VRE Bridge"; one
  `h1` each; the header's History entry carries `aria-current="page"` on both.
- [x] Route-table and `GET`-only expectations for `/vre-bridge/history` (Phase 3's test grows); the bridge's nav list
  gains History (Phase 3's nav-href test covers it).
- [x] `vre-bridge-web`: the History page, its filter form and pager, **Recent activity**, P28's phrase function
  (Accessibility table).
- [x] `vre-bridge-server`: the history handler, reads in `spawn_blocking`; at start, the ledger's last outcome and
  reason seeded from each project's latest `refresh` row (beside Phase 6's `last_check` seeding).
- [x] `docs/src/vre-bridge/operations.md` *The page*: the History page and the recent entries.
- [x] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [x] Run `just check`; it passes.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 8: Replaced generations are kept for an hour

Layer 3. Commit `feat(vre-bridge): keep a replaced generation an hour after its replacement (DEV-8575)`. Lands before
the button, so no build of the page refresh exists without it.

### dsp-repository

- [ ] Store tests (AC 11a), with explicit `now` values: three commits of one project within an hour leave every
  replaced generation; a commit after the grace period deletes those past it and keeps the current one; a recovery after
  the grace period does the same; a generation with no line gets one with `now` and survives the next commit; an
  unreadable `sync` or `media` token deletes nothing; a line more than 5 minutes in the future is treated as missing;
  a withdrawn project (both tokens `Missing`, its generations without lines) re-added and recovered keeps every
  generation on that pass (each gets a line with `now`).
- [ ] Store test: the instant is taken after the `sync` rename: the `now_after_rename` closure asserts the `sync` token
  already names the new generation when it is called; a failing record write leaves the tokens committed and is logged.
- [ ] Store test: `.replaced` and `.replaced.tmp` survive `delete_generations_except` and `delete_temp_tokens`.
- [ ] Reader tests: `sync-store` and `media-store` with a `.replaced` file in the project directory read the project as
  before (one test each, beside the existing `.ready.tmp` tests).
- [ ] Removal unchanged: an existing `remove_unlisted` test runs with a `.replaced` file present (REQ-D1.14).
- [ ] `vre-bridge-store`: the record module (parse, append, drop lines, rewrite by temp and rename);
  `GenerationWriter::commit(token, now_after_rename)` replacing the `keep` list; `Subtrees::recover(…, now)` likewise
  (`recovery.rs:46`), and `recover_project` (`:75`), the other path into `recover_one`. Both `commit` and
  `recover_one` compute what to keep through one shared function (token-named, lines younger than an hour, lines just
  stamped) before `delete_generations_except`, so the two paths cannot diverge. `remove_unlisted` does not reach
  `recover_one` (it withdraws tokens or deletes a whole tokenless project) and takes no `now`.
- [ ] `vre-bridge-server`: passes the `Clock`'s `now` to all of them (`start_work`, `nightly.rs` `prepare`, the
  refresh's recovery step at `refresh.rs:221`), and `Refresher`'s `writer.commit` (`refresh.rs:625`)
  gets a `now_after_rename` closure over `Refresher`'s own `clock`, cloned into the `spawn_blocking` closure.
- [ ] `areas/deposit/docs/adr/0005-…`: "The previous generation stays until the project's next successful refresh …"
  becomes the grace period and its record; the same bullet's "at start and before each nightly run the bridge …
  deletes the generations no token names" gains the grace period (a generation without a line is kept); "the Ready
  tokens are the bridge's only state about projects" gains the `.replaced` records; Considered Options gains a
  minimum interval between refreshes (rejected).
- [ ] `areas/deposit/vre-bridge/CLAUDE.md` and `CONTEXT.md` **Generation**: the grace period and its record.
- [ ] `docs/src/vre-bridge/operations.md` *Layout*: the record and the hour; *What to know*: "An accepted race" goes,
  disk cost of a burst, first recovery after a long outage deletes nothing (P11).
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 9: Refresh a project from the page

Layer 3. Commit `feat(vre-bridge): refresh one project from the page (DEV-8575)`. Artboards: `Main.dc.html` (the
Refresh buttons; click one for the started state), `Refreshing.dc.html` (the running state); `Refused.dc.html` is
superseded by the notice (P10).

### dsp-repository

- [ ] Server test (AC 11): with the lock free, a `POST` answers 303 to `/vre-bridge` at once, runs one forced refresh
  (`operator = true`) through `refresh_guarded`, and the status page shows the running line ("Refreshing 0803 since
  … UTC (<member>). Refresh is available again when it ends."), the row's state **Refreshing**, and no Refresh button
  in any row until it ends (`FakeVre` has no gated play today: `test_support.rs` gains one, e.g. a play that blocks
  until the test releases it).
- [ ] Server test (`Main.dc.html`): idle, each row has a Secondary Compact Refresh button in a `form method="post"`
  to `/vre-bridge/projects/<SC>/refresh`, named "Refresh <SC>"; none while the bridge is inactive.
- [ ] Server test (P22): with a gated page refresh running, the nightly run's time comes; the run waits for the lock,
  `Activity` stays `Page`, no `nightly_run` row is written until the run holds the lock, and the run then proceeds once.
- [ ] Server test: with the lock held (the test holds it) nothing starts and the `POST` answers 303 to
  `/vre-bridge?notice=lock_held&project=0868`, whose page shows the one-line Info notice "Refresh of 0868 not started:
  a nightly run or another refresh is running." above the projects table (REQ-D1.3, P10); no page of its own.
- [ ] Server test (P10, SR-5): an unknown `notice` value shows no notice; a `project` that fails `is_shortcode` (e.g.
  `<script>`) shows the notice without a project and never echoes the value. While `Activity` is `Nightly`, no row has
  a Refresh button and the running line says why. When the task ends, the lock is released before `Activity` reads
  idle (a `POST` right after idle starts).
- [ ] Server test: a busy dump slot ends it at once as `Failed(Busy)` (REQ-D1.2), and its history row is closed with
  that outcome, not left open.
- [ ] Server test: an inactive bridge answers 303 to `/vre-bridge` (the inactive page); a well-formed shortcode not
  allowlisted answers 303 to `/vre-bridge?notice=not_allowlisted&project=<SC>`, whose notice reads "Refresh of <SC>
  not started: it is not on the allowlist."; neither starts anything; a malformed segment 404 (REQ-D1.6, P9).
- [ ] Server test: a panicking refresh is reported `Failed(Internal)`, `Activity` returns to idle, the lock is released,
  and its history row is closed with `Failed(Internal)`.
- [ ] Server test (AC 12): the request's log line carries `project`, `vre_bridge.trigger = "page"`, `auth.subject`,
  `vre_bridge.result`; `refresh ended` carries the trigger; the counter increments with `trigger = page`; no address in
  any line (canary).
- [ ] Server test: the history gets one `refresh` row at the start with the account id, updated at the end through the
  report's `event_key` and never a second row (P3); a refused
  request one `refresh_refused` row; a bridge rebuilt over an open row closes it as interrupted (AC 8, 9); with no
  history (`None`) the page refresh runs and reports the same (P1).
- [ ] Route-table, CSRF (cross-site `POST` refused) and `GET`-changes-nothing expectations for the refresh route; a
  signed-out `POST` answers 303 to `/login?next=/vre-bridge`, a depositor-only `POST` 403 with `STAFF_ONLY` (P9; the
  first `POST` route, so Phase 3's extractor branch is tested here).
- [ ] `vre-bridge-server`: the handler (P10, as `operator_refresh` does it: `spawn_blocking(Lock::try_acquire)`, then
  `refresh_guarded`, calling `give_up` on `Err(Busy)`; every report the page task makes, `give_up`'s and the panic
  report included, carries `Trigger::Page` and the row's `event_key`, so `report_unrefreshed` takes both), `Activity::Page`, the background task (`withhold`, the outer
  task never aborted, the inner `refresh_guarded` awaited).
- [ ] `vre-bridge-web`: the row's Refresh button, the page refresh's running line, the refusal notice (P10); the
  history's "Refresh running", "Refresh not started: …" and "Refresh interrupted by a restart" phrases are already in
  P28's function from Phase 7.
- [ ] `areas/deposit/docs/adr/0005-…`: "An operator refreshes one project on demand with a `deposit-server` subcommand"
  gains the page refresh.
- [ ] `areas/deposit/vre-bridge/CLAUDE.md`: every page refresh goes through `refresh_guarded`; `CONTEXT.md` **Page
  refresh**.
- [ ] `docs/src/vre-bridge/operations.md`: the page refresh (in the container's log and metrics, unlike the operator's);
  *What to know*: the stale "stage and prod both dump from prod" bullet corrected (stage from `stage` and `rdu-31`, prod
  from `prod`, both at 06:00 UTC) and the busy-slot advice rewritten for that.
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 10: A client for every fully configured server

Layer 4. Commit `feat(vre-bridge): build a client for every fully configured server (DEV-8575)`.

### dsp-repository

- [ ] Core tests (`settings_tests.rs`): a server with URL, key id and key file configured but named by no allowlist
  entry is kept; one configured in part (a URL in `SERVERS` but no key id or no key file) is not kept and is not an
  error unless the allowlist names it. A key id, IIIF base or key file for a server id `SERVERS` does not name stays
  `UnknownServer`, as today (`settings.rs`, `by_server`).
- [ ] Server tests: a client is built for an unused fully configured server; one whose key file is unreadable is not
  offered, logged at warning, and the bridge stays active (P14); an allowlisted server's failing key still makes the
  bridge inactive. The configured server set handed to the page holds ids and base URLs only: a canary key id and key
  file path appear nowhere in it or its `Debug` (SR-4).
- [ ] `vre-bridge-core` `parse_servers`; `vre-bridge-server` `servers()` with the unused-server rule; the configured
  server set exposed to the page (ids and base URLs only, SR-4).
- [ ] `docs/src/vre-bridge/operations.md` *Settings*: every fully configured server gets a client.
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 11: One effective allowlist

Layer 4. Commit `refactor(vre-bridge): read one effective allowlist everywhere (DEV-8575)`. No behaviour change: with
no overrides the effective allowlist is the environment's.

### dsp-repository

- [ ] Core tests: `Allowlist::apply` for `add`, `remove`, `server` (P12): refuses a bad shortcode, an unknown or partly
  configured server, a DaTEI project without an IIIF base, a delta that empties the list (REQ-D2.5, D2.6); a delta that
  changes nothing is reported as such.
- [ ] Server test: a nightly run reads the effective allowlist once when it begins (an override applied mid-run through
  `Active::apply(delta)`, which this phase adds and Phase 12's handler calls, takes effect at the next run, gated
  `FakeClock`).
- [ ] Server test: after a removal by delta, the next nightly run's `report_online` drops the project from the
  ledger, so its `vre_bridge.project.*` gauges stop reporting it.
- [ ] `vre-bridge-core`: `Delta`, `Allowlist::apply`, `Overrides` (the deltas relative to the environment, kept minimal:
  removing an added project drops the add; setting a server back to the environment's drops the change).
- [ ] `vre-bridge-server`: `Active::overrides: Mutex<Overrides>`, `Active::allowlist()`, `Active::apply(delta)`
  (until Phase 12 only tests call it; a `#[cfg_attr(not(test), expect(dead_code))]` there, removed in Phase 12);
  `entry`, `shortcodes`, the page and the page refresh read it; the ledger keeps only effective-allowlist projects at
  each `report_online` (the gauges read the ledger, not the allowlist); `start_work`, `nightly.rs` `prepare` and `refresh_all` take the run's
  owned snapshot as a parameter (P12).
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 12: Override the allowlist from the page

Layer 4. Commit `feat(vre-bridge,deposit-server,mosaic): override the allowlist for the running process (DEV-8575)`.
Artboards: `Overrides.dc.html` (the page and the banner), `ConfirmOverride.dc.html` (the confirmation).

### dsp-repository

- [ ] Core test: `EDITOR_VRE_BRIDGE_OVERRIDES` parses `on` in any case as on; unset and empty as off; another value as
  unrecognised (off). Server test: `from_raw` logs one warning naming the variable for unrecognised, none otherwise
  (P13).
- [ ] `deposit-server` `config.rs` test table: the new variable passes through.
- [ ] Server test (AC 13): with the setting off, every override route (`/vre-bridge/overrides`, its confirm route)
  answers 404 for `GET` and `POST` for every account kind, signed out included, is absent from `route_paths()`, and
  the header has no **Overrides** entry (P8).
- [ ] Server test (`Overrides.dc.html`, P30): with it on, the header has **Overrides** after History, with
  `aria-current="page"` on the Overrides page and its confirmation; the page has the title "Overrides — DaSCH VRE
  Bridge", one `h1` "Overrides", the **Allowlist** table (Project, Server, the override column reading "added", "was
  <server>" or nothing, a "Remove <SC>" button per row in a `form method="get"` to the confirm route with
  `action=remove`), and one `form method="get"` to the confirm route with `action=add`, Project, Server (the configured
  servers, P14) and **Add or move**.
- [ ] Server tests (AC 14): with it on, add, remove and move each change what the next nightly run reads (fake `Vre`,
  gated `FakeClock`); **Add or move** of a listed project with another server confirms a move (`action=server` in the
  confirmation's form, `h1` "Move <SC> to <server>?"), with its own server a 303 to
  `/vre-bridge/overrides?notice=unchanged` showing "Nothing changed."; a fully configured server the environment
  does not use is selectable; an unknown or partly configured server, a bad shortcode, a DaTEI project without an
  IIIF base and an emptying change are refused with the Overrides page re-rendered, 409, at the confirm `GET` and at
  the `POST`: the one-line Danger alert always, the project or server field's `.error()` when that field is at fault,
  the form keeping its values (P9); an applied delta answers 303 to `/vre-bridge/overrides`, whose table shows it, one
  that by then changes nothing `?notice=unchanged`.
- [ ] Server test (P15, P27): with the lists differing, the banner (Warning) holds the one sentence with each
  difference in P15's vocabulary ("added 0854 from rdu-31", "removed 0868", "083C: rdu-31 › stage"; no "→"), the
  readonly textarea with the full target value and its `sr-only` label, **Copy**, and the line naming
  `EDITOR_VRE_BRIDGE_ALLOWLIST`, the `deposit` stack and both host_vars files; it is on the Status, History and
  Overrides pages and not on the confirmation; a net-zero sequence shows no banner.
- [ ] Server test (AC 15): a bridge built again from the same settings (`from_raw` twice on one cloned `RawSettings`) has
  no overrides.
- [ ] Rendering test (AC 16, `ConfirmOverride.dc.html`, P16): each confirmation has the title "Confirm override — DaSCH
  VRE Bridge", the question as its one `h1`, one sentence stating its public effect with P16's branches (online or
  not; add, move, remove) ending "a restart reverts it", **Confirm** (Danger for a removal, else Primary) in a `form
  method="post"` to `/vre-bridge/overrides` with hidden `action`, `shortcode`, `server`, and **Cancel** linking
  `/vre-bridge/overrides`; no banner.
- [ ] Server tests: an inactive bridge refuses every override, its header has no **Overrides** entry, and `GET` and
  `POST` on each override route answer 303 to `/vre-bridge` (REQ-D2.9, P29); two members' deltas both apply (no lost
  update); each change logs `auth.subject` with no address and appends an `override` row with the account id
  (REQ-D2.8), shown in the history in P28's phrases; with no history the override applies and logs the same (P1).
- [ ] Route-table, CSRF and `GET`-changes-nothing expectations for the override routes (`GET /vre-bridge/overrides`
  renders the page and changes nothing).
- [ ] Mosaic test (`modules/mosaic/tiles/src/components/form/textarea/mod.rs`): `.readonly()` renders `readonly` and
  never `disabled`, `.label_hidden()` keeps the `label for` but visually hidden (as `select`'s does); then the
  setters, and the playground's textarea showcase (`playground/src/showcase/textarea.rs`)
  gains a read-only example (P15). Run `bazel test //modules/mosaic/tiles/...` while iterating.
- [ ] Banner uses `copy_button` beside the readonly textarea; the CSP test at `router.rs:506` stays as the guard that
  the tile's inline handler keeps running (P15).
- [ ] Server tests: a confirm whose state changed before its `POST` (another member's delta in between) re-renders the
  Overrides page with the current reason, 409; a page refresh in flight finishes when an override removes its project.
- [ ] `vre-bridge-core` `RawSettings.overrides` and its parse; `deposit-server` `VreBridgeConfig` and
  `vre_bridge_settings` line (`areas/deposit/vre-bridge/CLAUDE.md`'s path for a new variable).
- [ ] `vre-bridge-server`: the Overrides page, confirm and apply handlers, the add-to-move turn at confirm (P8);
  `vre-bridge-web`: the Overrides page, its form, the confirmation, the banner (on every page but the confirmation),
  the nav list's Overrides entry when on.
- [ ] The operator's refresh unchanged (reads the environment only); a test that it ignores an override is not possible
  across processes, so `operations.md` states it (REQ-D2.11).
- [ ] `areas/deposit/docs/adr/0005-…`: "The allowlist and the servers are `deposit-server`'s environment" gains the
  environment as source of truth and in-memory overrides lost at restart; Considered Options gains a persistent override
  store (rejected).
- [ ] `areas/deposit/vre-bridge/CONTEXT.md`: **Override**, **Effective allowlist**; `CLAUDE.md`: the effective allowlist.
- [ ] `docs/src/vre-bridge/operations.md`: the Overrides page, `EDITOR_VRE_BRIDGE_OVERRIDES` in *Settings*, the banner
  and how to make a change lasting (the ops-deploy host variable `VRE_BRIDGE_ALLOWLIST` and `deposit.yml`, which the
  page does not name), stage reverting at every merge to `main`, the operator's refresh not seeing overrides.
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase O: ops-deploy enables overrides on stage

Separate draft PR in ops-deploy (not part of the stack), assigned to Balduin, DEV-8575. Work in a new worktree under
`/Users/balduinlandolt/Documents/GitHub/dasch-swiss/ops-deploy/.claude/worktrees/` on a fresh branch from `origin/main`
(the local `main` is behind; `git fetch` first). ops-deploy's convention: `type(scope): subject (TICKET)`.

### ops-deploy

- [ ] `deposit.yml` `deposit_vre_bridge_env`: `- key: EDITOR_VRE_BRIDGE_OVERRIDES` with
  `value: "{{ VRE_BRIDGE_OVERRIDES | default('') }}"` and a one-line comment (an empty value is off; learning
  `empty-composite-input-beats-compose-env-file`: confirm from the template that prod, which does not set
  `VRE_BRIDGE_OVERRIDES`, renders an empty value, which the bridge reads as off; no prod access needed).
- [ ] `host_vars/deposit-stage-01.yml`: `VRE_BRIDGE_OVERRIDES: "on"` beside the other `VRE_BRIDGE_*` values, one-line
  comment; `host_vars/deposit-prod-01.yml` unchanged.
- [ ] PR body: what the setting does, that it reverts at each restart, and that the PR merges only after a deposit
  release containing layer 4 has reached stage (before that the variable is ignored, so an earlier merge is harmless but
  reads as if overrides existed).
- [ ] Run `just lint ALL` (ansible-lint over the repository; `just install` first if it is missing; a bare `just lint`
  from the root fails, since it derives a role from the working directory); it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Final review (after Phase 12 and O)

Run once across the whole stack (owner's rule: one cross-stack review, not one per PR): `just check && just test` on
each layer's head; the editor E2E and a11y suites (`just css-editor-release`, `just test-e2e-editor`,
`just test-a11y-editor`), since the editor header gains the **VRE Bridge** link and `/` changes; `eng:test-browser`
(Agent Browser CLI, once at the end) on the binary with a Staff-only, an RDU, a depositor-in-`staff` and a
depositor-only session against a fixture bridge with overrides on, covering the keyboard path, contrast pairs and
reflow in the Accessibility section, and a side-by-side check of each page against its artboard in `design/`
(Status idle and refreshing, History filtered and not, Inactive, the 403, Overrides with the banner, a confirmation,
the editor header's link): structure, labels, order and what is absent (no explanatory text, no pending-removal line,
no banner on the confirmation). A difference not listed in the PRD's *Design* section is a finding.

## Human Actions

| Id | Action | Who | When | Why not the agent |
|----|--------|-----|------|-------------------|
| H1 | Merge the stack bottom-up with `gh stack merge --rebase` after #701 has merged; never `--delete-branch` a layer with a PR above | Owner | after ship | Merging is the owner's decision |
| H2 | Merge the ops-deploy PR only after a deposit release containing layer 4 has reached stage | Owner | after ship | Deploy order and release are the owner's decision |
| H3 | AC 17 on stage after each layer's deploy: a DaSCH member signs in with Google and sees the page; after layer 3, refreshes 0803 and sees it running, then refreshed; after layer 4 and H2, adds and removes an override and copies the banner's value | Owner with a DaSCH member account | after ship | Real Google accounts and the deployed stage |
| H4 | Decide whether to add a Grafana alert on `vre_bridge.location.free` (operations.md suggests one) | Owner | after ship | Alerting is configured in Grafana, outside both repositories |

## Acceptance Criteria

- [ ] PRD AC 1–16 each covered by the tests named in the phases; AC 17 by H3.
- [ ] Every bridge route has an expectation per account kind; every `POST` refuses a cross-site request and its `GET`
  changes nothing.
- [ ] No address, cookie, session token, key or key path reaches a log line, a history row or a page (canary tests).
- [ ] Without `EDITOR_DB_DIR` the bridge keeps no history; without `EDITOR_VRE_BRIDGE_OVERRIDES` no override route or
  control exists; with an inactive bridge the page renders 200 with the reason.
- [ ] A replaced generation is never deleted within an hour of its replacement, on every refresh path.
- [ ] Each bridge page matches its artboard in `design/`, apart from the differences the PRD's *Design* section lists;
  the bridge's pages carry its own header and minimal footer, never the editor's; the two headers' quiet links show
  exactly to the accounts PRD REQ-A.6 names.
- [ ] Accessibility: on `/vre-bridge` a keyboard-only pass reaches the bridge's navigation, the quiet link, every
  Refresh button, the history filter, the pager and (overrides on) every Remove, the add-or-move form, the banner's
  textarea and Copy, with visible focus throughout; the Status, History, Overrides and confirmation pages each have a
  distinct `<title>` and one `h1`; at 320 px and 400 % zoom only tables scroll horizontally, inside their container
  (`eng:test-browser` Phase 5.1).
- [ ] `just check && just test` passes on each layer's head; `just commit-lint <parent>` passes per layer.

## Dependencies & Risks

- **#701 in review.** The stack sits on its head; a change there means a restack. #701 itself is never changed here.
- **Design:** approved by the owner on 2026-12-15 (`design/`, the canvas in the Overview), folded in after Phases 1
  and 2. The canvas's CSS is a write-up over the DPE tokens, not the editor's stylesheet: where a Mosaic tile's look
  differs in detail, the tile wins (Overview).
- **`statvfs` through virtiofs** reports the `bridge` dataset's quota: assumed by the PRD, not verified on the hosts.
  H3 on stage compares the page's figures with `zfs list` if the owner checks.
- **WAL on the `db` dataset** across two processes in one container needs working shared memory on virtiofs; same
  kernel, so expected to work; unverified on the hosts. A failure shows as "history unavailable", never as a stopped
  bridge.
- **`rustix` under Bazel and musl**: Phase 5 checks the alias builds on both platforms before using it.
- **Disk cost of the grace period**: a burst of refreshes keeps one generation per refresh for an hour on the 10 GiB
  quota; the page's free space and the gauge show it.

## Risk Analysis & Mitigation

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| A route open to a non-Staff account | L | H | One extractor; capability functions; route-table test per account kind |
| Page refresh racing a reader's stale token | M without the grace period | H | Phase 8 lands before Phase 9; tests with explicit `now` |
| History write stalls a refresh or the server | L | H | Writer thread, channel, `busy_timeout` 2 s, drop on failure; unwritable-file test |
| Overrides lost silently at a stage deploy | H (by design) | M | Banner and confirmation wording; ops-deploy as the lasting path |
| The second header breaks the editor's or drifts from it | L | M | One shared document function and shared sign-out and `is_current` (P24); shell tests over both entry points, both Staff tests, `header_menu`, E2E in the final review |
| An unused server's bad key makes the bridge inactive | L | M | P14: not offered, warning only |
| Interrupted-sweep closes a live operator refresh | L | L | Operator rows are written at the end only (P3) |

## Success Metrics

- Baseline: on #701's head, `/` renders the staff page for a Staff-only account and the bridge has no routes; after
  layer 1, `/` redirects there and the page renders for each Staff kind (Phase 3 tests).
- After H3 on stage: the page's project table matches the `vre_bridge.project.*` gauges in Grafana for the same time;
  a page refresh of 0803 shows in the container's log with `vre_bridge.trigger = page` and in the history.
- Over the first week on stage: no `refresh ended` of a page refresh with `Failed(Internal)`; free space stays above
  20 % on the `bridge` dataset.

## References

- PRD: `docs/specs/2026-12-15-vre-bridge-admin-page/01-vre-bridge-admin-page-PRD.md`; earlier plans
  `docs/specs/2026-11-19-vre-bridge/02-feat-vre-bridge-plan.md`, `docs/specs/2026-12-14-editor-google-sign-in/02-feat-editor-google-sign-in-plan.md`.
- Bridge: `areas/deposit/vre-bridge/server/src/bridge.rs` (`Inactive` 34, `VreBridge` 53, `Active` 62, `from_raw` 82,
  `operator_refresh` 171, `refresh_guarded` 219, `entry` 268, `shortcodes` 277, `servers` 488);
  `server/src/report.rs` (`RefreshReport` 25, `Report` 51, `LogReport` 61, `OtelReport` 99, map 104);
  `server/src/nightly.rs` (`prepare` 113, `refresh_all` 187); `server/src/clock.rs`; `server/src/test_support.rs`.
- Core: `core/src/settings.rs` (`Allowlist` 123, `Settings::parse` 254, `check_iiif_bases` 299, `parse_servers` 432);
  `core/src/decide.rs` (`decide` 89).
- Store: `store/src/writer.rs` (`commit` 249, `keep` 291-305); `store/src/recovery.rs` (`recover_one` 79);
  `store/src/lock.rs` (`try_acquire` 31, `record_nightly` 73); `store/src/lib.rs` (`delete_generations_except` 208,
  `delete_temp_tokens` 223); `store/src/online.rs` (`online` 34).
- Readers: `shared/stand-in/src/lib.rs` (`known_projects` 276, `read_token` 217); `areas/access/sync/store/src/lib.rs`
  (`location_present` 225).
- Identity and editor: `areas/deposit/editor/ports/src/lib.rs` (`Group` 30, `Groups` 64, `Actor` 104, `Authenticator`
  171, `UserDirectory` 181); `areas/deposit/identity/store/src/live.rs` (20, 56);
  `areas/deposit/identity/store/src/schema.rs` (`MIGRATIONS` 21, pin test 171); `editor/web/src/handlers/auth.rs`
  (`menu` 86, `Authenticated` 118); `editor/web/src/shell.rs` (`root` 76, Staff tests 207, 222);
  `editor/web/src/routes.rs` (215);
  `identity/web/src/routes.rs` (145).
- Shell: `areas/deposit/shell/src/view.rs` (`MenuRole` 25, `Menu` 37, `Home` 44, `for_role` 59, `items` 80, `home`
  101, `page` 137); `shell/src/lib.rs` (`RDU_ONLY` 26, `NOT_FOR_STAFF` 28); `shell/src/components/global/header.rs`
  (`header` 17, `is_current` 72), `footer.rs` (`LEGAL_LINKS` 5, `VERSION` 12, `footer` 22); `shell/src/pages/mod.rs`
  (`status_page` 9); `identity/web/src/pages/depositors.rs` (`confirm_removal` 300, the confirmation pattern).
- Design: `docs/specs/2026-12-15-vre-bridge-admin-page/design/` (the nine `.dc.html` artboards, `canvas.json`,
  `mosaic-tiles.css`); canvas <https://claude.ai/artifact/Ue5rSXyuFxkrGHDTpyysqE>.
- Server: `areas/deposit/server/src/router.rs` (`build_app` 40, `build_router` 114); `serve.rs` (111-129); `cli.rs`
  (`vre_bridge_refresh` 75, its `from_raw` call 98); `config.rs` (`db_dir` 238, `vre_bridge_settings` 799); `page_url.rs` (30); `cross_capability.rs` (631).
- ADRs: root `docs/adr/0003-one-modulith-per-area.md`; `areas/deposit/docs/adr/0005-the-vre-bridge-feeds-the-access-areas-stand-ins.md`;
  `areas/deposit/docs/adr/0006-dasch-members-sign-in-with-google.md`; `docs/adr/CLAUDE.md`.
- ops-deploy (`origin/main`): `deposit.yml` (`deposit_vre_bridge_env` 63-94), `host_vars/deposit-stage-01.yml`
  (106-116), `host_vars/deposit-prod-01.yml` (106-113).
- Learnings: `docs/learnings/build-errors/crates-hub-aliases-are-manual-wildcard-builds-nothing.md`;
  `docs/learnings/configuration-errors/empty-composite-input-beats-compose-env-file.md`;
  `docs/learnings/test-setup/env-gated-live-tests-pass-vacuously.md`; dasch-specs
  `learnings/best-practices/deferred-work-lost-across-phase-handoffs.md`.
