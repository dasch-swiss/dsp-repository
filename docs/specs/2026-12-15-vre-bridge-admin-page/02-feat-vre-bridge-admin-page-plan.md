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
   `vre-bridge-server` gains routes, the extractor and `VreBridge::router`. The shell's menu gets a **VRE bridge** entry
   for Staff, a Staff-only account's home becomes `/vre-bridge`, and `deposit-server` merges a third router.
2. **Status** (Phases 4–5): the project table from tokens and the in-memory state the gauges read, pending removals,
   what runs now, and the free space by `statvfs`, also exported as a gauge.
3. **History** (Phases 6–7): `<EDITOR_DB_DIR>/vre-bridge.sqlite`, written by `vre-bridge-store` through a writer thread,
   fed by a `HistoryReport` beside `OtelReport`; shown newest first, paged, filterable.
4. **Page refresh** (Phases 8–9): first the grace period in `vre-bridge-store` (replaced generations stay one hour,
   recorded by the bridge), then the `POST` that takes the lock without waiting and runs one forced refresh in a
   background task through `refresh_guarded`.
5. **Overrides** (Phases 10–12): clients for every fully configured server, one effective allowlist read everywhere,
   then the override routes, confirmation pages and the banner behind `EDITOR_VRE_BRIDGE_OVERRIDES`.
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
  root-reserved blocks), total `f_blocks × f_frsize`. Locations whose `st_dev` (`rustix::fs::stat`) and totals match
  are shown once; `f_fsid` has no reliable meaning (rustix's own docs), least of all through virtiofs. Low space warns,
  never refuses a refresh: the dataset quota is the hard stop.
- **P5. The page reads tokens, never walks a generation.** `Subtrees::online` measures sizes by walking the generation,
  which REQ-B.5 forbids at render. A new `Subtrees::token_status(shortcode)` builds on the existing
  `Subtrees::read_tokens` (`store/src/lib.rs:129`, both `TokenState`s) and adds `online`'s "both valid and naming one
  generation" check, without its size walk. Sizes, last check, last write and last outcome come from the in-memory
  project state, which moves out of `OtelReport` into a `ProjectLedger` shared by `Active`, `OtelReport` and the page.
  Today's `ProjectState` holds only `status` and `last_check`; the ledger's entry gains the last outcome and its reason,
  set by each refresh report. With a history,
  the last outcome after a restart comes from it (Phase 7); without, "not measured since the last start".
- **P6. `Menu` becomes a struct of what the viewer may open.** Options: (a) more `MenuRole` variants (a combination per
  variant: depositor+staff, rdu, …); (b) a struct. Chosen (b): `Menu { work: Option<WorkMenu>, bridge: bool }`,
  `WorkMenu::{Depositor, Rdu { pending_reviews: Option<usize> }}`, built by
  `Menu::new(work: Option<MenuRole>, bridge: bool, pending_reviews)`, the count awaited only for RDU, as today. `MenuRole`
  keeps `Depositor` and `Rdu` and loses `Staff`. Callers compute `bridge` from `groups.has(Staff)`: a link, not a right;
  the right is the bridge's `may_see_bridge`. `Menu::home()`: `Home::PROJECTS` with a work menu, else `Home::BRIDGE`
  (`/vre-bridge`, "Go to the VRE bridge"); `Home::START` stays for pages with no viewer. On bridge pages the bridge
  builds `work` from its principal's groups with `pending_reviews: None` (REQ-A.6's fallback).
- **P7. Root ADR-0003 keeps its decision; its two VRE bridge examples are corrected.** The PRD says ADR-0003 needs no
  change. Its decision does not change, but l.66-67 and l.157-159 name the VRE bridge as the example of a capability with
  no routes and no `web` crate (the second at l.158), which Phase 3 makes false; l.11 and l.84 stay true. Chosen: rewrite those two examples in Phase 3 (a fact, not a
  decision); rejected: leaving a false example in a live ADR.
- **P8. Routes.**
  - `GET /vre-bridge`: the page, with the latest 20 history entries (Phase 7).
  - `GET /vre-bridge/history?project=<SC>&page=<n>`: the full history, 50 per page, newest first; ordering
    `(at DESC, id DESC)`; offset paging (30 days bound the volume). `project` must pass `is_shortcode` or the answer is
    404 (SR-5); a well-formed shortcode with no entries shows an empty list. Entries with no project are hidden while
    filtered. A `page` past the end shows an empty page with a link to the first.
  - `POST /vre-bridge/projects/{shortcode}/refresh`; its `GET` answers 303 to `/vre-bridge`.
  - `GET /vre-bridge/overrides/confirm?action=add|remove|server&shortcode=…&server=…`: validates and renders the
    confirmation (or re-renders the page with the reason); `POST /vre-bridge/overrides` applies; `GET /vre-bridge/overrides`
    answers 303 to the page; a delta that applies answers 303 to `/vre-bridge?notice=applied`, one that changes
    nothing to `?notice=unchanged` (P10's fixed set). With overrides off, the override routes are not mounted and not
    in `route_paths()`, so every method answers the 404 page for every account kind, signed out included (no login
    redirect).
- **P9. Refusals.** A route segment or `project` that is not a shortcode: 404 page. A well-formed shortcode that is not
  effectively allowlisted, an inactive bridge, a held lock, a refused override: the page re-rendered with the reason in an
  alert, status 409; an override refused at the confirm `GET` or the apply `POST` is the same 409 re-render, the
  form keeping its values, the Danger alert stating the reason, and the field at fault (shortcode or server) also
  carrying it through the tile's `.error()` when one is; an emptying change or a missing IIIF base has the alert only.
  The re-render happens at the `POST` URL; a reload resubmits, which the lock, the validation and CSRF make harmless
  (accepted). A refusal by group: 403 with `STAFF_ONLY`. The CSRF layer keeps its own response. A `POST` without a
  live session redirects to `/login?next=/vre-bridge` (never to the `POST` path).
- **P10. The lock is taken in the request.** The refresh handler runs `Lock::try_acquire` in `spawn_blocking` before it
  answers, sets the "page refresh running" state, then spawns the task holding the lock and redirects. A reload therefore
  never shows idle before the task starts, and "lock held" is answered on the same request. REQ-D1.8's result "too soon"
  is dropped (REQ-D1.5 removes the interval; the PRD's list is superseded on that point, not a gap); results are
  `started`, `lock_held`, `not_allowlisted`, `inactive`. In the task the `Activity` guard is declared before the
  `Arc<Lock>`, so the lock drops first and the page never shows idle while the lock is still held. A started refresh
  answers 303 to `/vre-bridge?notice=started`; `notice` is read from a fixed set (`started`, `applied`, `unchanged`;
  anything else is ignored, SR-5) and renders the Success or Info alert. Refusals are not redirected: they re-render
  with 409 (P9).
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
  `textarea` has no read-only state today, so Phase 12 adds a `readonly()` setter to it (an extension of an existing
  tile, with its test and playground example); readonly, never `disabled`, so the value stays focusable and selectable. The banner text names the
  variable, its ops-deploy host variable `VRE_BRIDGE_ALLOWLIST`, the `deposit` stack, `deposit.yml`, both host_vars files,
  "this process only, lost at restart", and each difference in a fixed vocabulary: "added SC from S", "removed SC",
  "SC: server A → B". A net-zero sequence shows no banner.
- **P16. Override confirmation wording branches** on the project's state: a server change for a project that is not
  online says it will be fetched from the new server, not that it replaces what is online; an add of a project pending
  removal says its data is still on disk until removed. Changes made during a nightly run take effect at the next run,
  and the confirmation says so when one is running.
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
- **Design system.** No Claude Design pass was run (hands-off). The page uses Mosaic tiles and the shell's existing
  patterns (table, alert, badge, button, `impact_card`, `copy_button`); no new tile, one extension of an existing
  one (`textarea` gains `readonly()`, P15). An unavailable Refresh button and a pager link with no target are not
  rendered, rather than `aria-disabled`, the button tile's `.disabled()` (a boolean `disabled`, which takes it out of
  the tab order) or the link tile's `.disabled()`: the reason is in text on the page. A second use of the banner's
  textarea-plus-copy pattern would lift it into Mosaic with `/add-mosaic-component`.

## Technical Considerations

**Crate placement** (ADR-0003; `check-capability-deps.sh` picks the new crates up by directory, so it needs no edit,
and `check-views-no-axum.sh` lists only the `web` crates that hold handlers, which `vre-bridge-web` does not, so the
PRD's scope note for it needs no change either;
`ports` may take no `@crates//:` dependency, `web` beside a `server` bans database crates and web frameworks):

| Crate | New / changed | Holds |
|---|---|---|
| `vre-bridge-ports` (`ports/`, new) | new | `Group`, `Groups` (bitset, `Display` as `editor_ports::Groups`), `Principal { account_id, display_name, groups, signed_out_at }`, `Authenticator`, `Directory`, `PortFuture`, `Unavailable`; `may_see_bridge`, `may_refresh`, `may_override` (each `groups.has(Group::Staff)`) |
| `vre-bridge-web` (`web/`, new) | new | views over `deposit-shell` and `mosaic-tiles`: the page, history page, confirmations, banner |
| `vre-bridge-server` | changed | `VreBridge::router`, `VreBridge::route_paths`, handlers, the `Staff` extractor, `ProjectLedger`, sampler, page refresh, overrides |
| `vre-bridge-core` | changed | `Allowlist::apply`, `Delta`, override rules, `RawSettings.overrides`, `parse_servers` for every configured server |
| `vre-bridge-store` | changed | `token_status`, `free_space`, the grace record, `History` (rusqlite) |
| `identity-store` | changed | `LiveBridgeAuthenticator`, `LiveBridgeDirectory` (deps: `vre-bridge-ports`) |
| `deposit-shell` | changed | `Menu` struct, `Home::BRIDGE`, `STAFF_ONLY`, new `NOT_FOR_STAFF` text |
| `editor-web`, `identity-web` | changed | menu construction, `/` redirect, staff page removed, Staff tests |
| `deposit-server` | changed | builds the bridge before `build_app`, third router, `page_url`, history path, `EDITOR_VRE_BRIDGE_OVERRIDES` |

Visibility: `vre-bridge-ports` grants `vre-bridge-server`, `vre-bridge-web`, `identity-store` (+ its test-support
target) and `//areas/deposit/server:__pkg__`; `vre-bridge-web` grants `vre-bridge-server` alone.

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
Refresh button (the lock is one for all projects), and the "running now" section says what runs and that refreshes
are offered again when it ends. An operator's refresh in another process is invisible until its history row; a
`POST` meanwhile gets the 409 "lock held".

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

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|---|---|---|---|---|---|
| Header **VRE bridge** entry | shell header menu link | In the menu's order, after the work entries | Link, `aria-current="page"` on bridge pages | Rendered only when `bridge` is true; hidden otherwise | None |
| Status summary (active, next run UTC and local, running now) | shell page, Mosaic `alert` (Info for inactive, never Warning unless action is needed) | Not focusable | One `h1` "VRE bridge"; `h2` per section | n/a | None; full page load |
| Project table | Mosaic `table` tiles, `table_head_cell` headers, `badge` (Secondary "Online", Secondary "Offline", Danger "Unreadable") | The table's scroll region is one tab stop (the tile's `tabindex="0"`, `role="region"` named by its caption), then the rows' Refresh buttons | Unique caption "Projects"; column headers; badge text carries the state, not colour alone | n/a | None |
| Refresh button (per row) | Mosaic `button` (Secondary, Submit) in a `form method="post"` | In row order | Visible text "Refresh", name "Refresh 0803" through the tile's `.aria_label()` (contains the visible text, WCAG 2.5.3) | Not rendered while anything runs (`Activity` not `Idle`: the refreshing row says "Refreshing since …, started by …", the "running now" section says a nightly run or page refresh runs and that refresh returns when it ends) or while the bridge is inactive (the page's Info alert says why, once) | None; the redirected page states the result in an `alert` |
| Pending removal list | Mosaic `table` | One tab stop (scroll region) | Unique caption "Pending removal"; headers | n/a | None |
| Free space | Mosaic `table`; `badge` Warning "Low space" under 20 % free (action needed), Danger "Unreadable" | One tab stop (scroll region) | Unique caption "Free space"; percent and bytes as text | n/a | None |
| History list and page | Mosaic `table`; pager as two Mosaic `link`s inside `nav aria-label="History pages"`; filter as a `form method="get"` with Mosaic `select` and a Submit `button` | Filter select, Apply, table region, Previous/Next | Unique caption "History"; `select` labelled "Project", first option "All projects" through the tile's `.placeholder()` (empty value, not disabled), then the effective allowlist's shortcodes and every other project the history holds, sorted; links named "Newer entries" / "Older entries" | A link with no target is not rendered | None |
| Refusal and result notices | Mosaic `alert` as the first element of `main` after the `h1`: Danger for a refusal (409), Success for "refresh started" / "override applied" (`?notice=`, P10), Info for "nothing changed" | Not focusable; no focus move (a full page load starts at the top, where the alert is) | Text | n/a | None relied on: these are page-load messages found by reading from the top; the Danger tile's `role="alert"` may or may not announce in an already parsed document (`alert/mod.rs` says so) |
| Override forms (overrides on) | Mosaic `select` (project, server) and `text_field` (shortcode) in `form method="get"` to the confirm route; Submit `button` | In form order | Labels on every field; a re-render's reason in the Danger alert (P9), and on the field at fault, when one is, through the tile's `.error()` (it wires `aria-describedby`, `aria-invalid` and its live region), that field `autofocus`ed | Not rendered with overrides off | The tile's error live region |
| Override confirmation | shell `impact_card` holding the public effect; Submit "Apply" in `form method="post"` (Danger for a removal, Primary for an add or a server change, as `identity-web`'s `confirm_removal` does), Mosaic `link` "Cancel" | Card text, Apply, Cancel | Distinct `<title>`, one `h1` | n/a | None |
| Override banner | Mosaic `alert` (Warning: the member must act in ops-deploy), Mosaic `textarea` with the new `readonly()` (P15) labelled "Target value of EDITOR_VRE_BRIDGE_ALLOWLIST", Mosaic `copy_button` (P15) | Textarea, then Copy | Label via `label for`; copy result to the copy button's `aria-live` node | Textarea readonly and focusable, never disabled | Copy result via the tile's live region |
| 403 / 404 home link | shell status pages | Unchanged | Staff-only: "Go to the VRE bridge" | n/a | None |

Contrast pairs to measure on the rendered page: badge text on each badge tint (Secondary, Danger, Warning), the alert
texts (Info, Success, Danger, Warning), the readonly textarea's text and border (a text field, not a disabled one),
the Refresh button text and its focus ring. The skip link and `main` landmark come from the shell's `view::page` and
are kept. When the views build bodies for `alert` or `table`, inner markup is bound to a `let` first (Mosaic's
`CLAUDE.md`: `maudfmt` skips `html!` blocks nested as arguments), and a `@match` scrutinee is bound with `@let` first
(maudfmt rewrites it otherwise and `clippy::blocks_in_conditions` fails; dasch-specs learning
`maudfmt-adoption-no-check-mode-and-clippy-gotchas`). Titles, through `view::page` with the suffix the shell's other
callers add: "VRE bridge", "VRE bridge history" (filtered: "VRE bridge history: 0803"), "Confirm override"; a 409
re-render keeps its page's title. Reflow: the page,
history page and confirmation at 320 px and 400 % zoom: tables scroll inside their own container (the shell's table
wrapper), nothing else scrolls horizontally.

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

- [ ] The spec commit lands first on the branch: `docs(docs): specify and plan the VRE bridge admin page (DEV-8575)`
  (already made when this plan was written; verify it is the branch's first commit above #701).
- [ ] `areas/deposit/docs/adr/0006-dasch-members-sign-in-with-google.md`: H1 *DaSCH members sign in to the editor with
  Google*; keeps the method, the two domain gates, matching by verified address, the library, edu-ID as successor, the
  sign-in Considered Options and `Enforced by:` lines (`test_admit_*`, the flow tests, the consent screen).
- [ ] New `areas/deposit/docs/adr/0007-access-is-group-membership.md`: groups say who people are (`depositor`, `staff`,
  `rdu`, any combination); `rdu` counts as `staff` by `Groups::has`; rights are asked per group through one function per
  capability; Staff grants nothing yet beyond `/` and `/logout` (Phase 3 rewrites this clause). Considered Options:
  *deferred* roles beside groups (what brings them back), rejected one role per account, rejected a stored `staff` row
  for RDU, chosen group membership. `Enforced by:` `test_groups_has_rdu_always_counts_as_staff`, the `user_groups` schema
  tests, `test_every_editor_route_refuses_a_staff_session_with_the_403_page`, identity's twin.
- [ ] Citations moved, each checked for which half it cites: `ARCH-MAP.md:537` → 0007; `ARCH-MAP.md:1989`, `:2044` stay
  0006; `docs/src/editor/architecture.md:113` split into both; `docs/src/repo_structure.md:7` split into both;
  `docs/src/decisions.md:72` retitled, a 0007 row added; `docs/src/editor/authentication.md` Authorization section cites
  0007; `areas/deposit/identity/CONTEXT.md` **Staff** term cites 0007. Sign-in citations that stay 0006:
  `areas/deposit/identity/CONTEXT.md:45`, `docs/src/editor/authentication.md:3`, `:15`, `:143`,
  `docs/src/editor/google-oauth-client.md:4`. No blind replace: "ADR-0006" also names root ADR-0006 and dsp-cli's
  ADR-0006 (e.g. `docs/adr/CLAUDE.md:5`, `docs/src/decisions.md:33`, `ARCH-MAP.md:2019`, `check-adr-refs.sh:14`),
  which stay untouched.
- [ ] `.github/scripts/check-adr-refs.sh` passes (it runs in `just check`).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: The bridge's ports and identity's adapters

Layer 1. Commit `feat(vre-bridge,identity): declare who is asking the VRE bridge, implemented by identity (DEV-8575)`.

### dsp-repository

- [ ] Table test in `vre-bridge-ports`: `may_see_bridge`, `may_refresh`, `may_override` over all eight combinations of
  `depositor`, `staff`, `rdu`, the two with `rdu` but not `staff` included although identity never hands them over (RDU
  always comes with `staff`): yes exactly when `staff` is held (AC 3). Catches: a right granted to a depositor-only account or keyed on `rdu`.
- [ ] Test: `Groups` displays as `editor_ports::Groups` does (`staff+rdu`, empty for none). Catches: log form drift.
- [ ] `areas/deposit/vre-bridge/ports/` crate (`BUILD.bazel`, `src/lib.rs`, `fake.rs` behind a `test-support` feature
  with `FakeAuthenticator`, `FakeDirectory`), `std` only, visibility per *Technical Considerations*.
- [ ] Tests in `identity-store`: `LiveBridgeAuthenticator` returns the principal for a live session with every group
  (an RDU account carries `staff`), `None` for no, expired or ended session, and touches the idle timer as
  `LiveAuthenticator` does; `LiveBridgeDirectory` returns names for known ids and omits a removed one.
- [ ] `identity-store` `live.rs` (or `live_bridge.rs`): both adapters, re-exported in `lib.rs`; `BUILD.bazel` deps on
  `vre-bridge-ports` for `identity_store` and `identity_store_test_support`.
- [ ] `areas/deposit/identity/CLAUDE.md`: the two adapters in "Where identity lives".
- [ ] `areas/deposit/vre-bridge/CLAUDE.md`: six crates; `ports`' role and ban (no `@crates`).
- [ ] `ARCH-MAP.md` via `/dune:dune-map`: `vre-bridge-ports`, `identity-store → vre-bridge-ports`.
- [ ] `docs/src/repo_structure.md`: the crate row.
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: A bridge page that DaSCH members reach

Layer 1. Commit `feat(vre-bridge,deposit-shell,editor,identity,deposit-server): give DaSCH members a VRE bridge page
(DEV-8575)`. The page here shows whether the bridge is active (with the `Inactive` reason), the next nightly run in UTC
and the configured time zone, and the nightly-run record's date; Phase 4 adds the projects.

### dsp-repository

- [ ] `vre-bridge-server` route-table test: every route in `route_paths()` has an expectation for each account kind
  (Staff only, RDU, depositor in `staff`, depositor only, signed out); a route without one fails the test (AC 2,
  REQ-A.8). Expectations: the first three 200 (or the route's own answer), depositor only 403 with `STAFF_ONLY` and no
  **VRE bridge** entry, signed out 303 to `/login?next=<path>` for `GET`.
- [ ] Test: each `POST` route's `GET` answers 303 to `/vre-bridge` and changes nothing (SR-2); the table grows with
  later phases' routes.
- [ ] Test: a refusal logs `auth.subject` and `auth.groups`, no address (capturing subscriber; a canary account address
  `canary-addr@example.invalid` must appear nowhere).
- [ ] Test: with an inactive bridge (`NotConfigured`, and `Invalid` naming the variable) the page answers 200, names the
  reason, shows no project table, and has the title "VRE bridge" and one `h1` (REQ-A.10). With an `Invalid` reason over
  settings whose key id, key file path and a token are canaries, none of them appears in the page (SR-4).
- [ ] `deposit-shell` tests: `Menu::new` renders **VRE bridge** at `/vre-bridge` for `bridge = true` whatever the work
  menu; Staff only has only that entry; the count future is never polled without RDU; `Menu::home()` is `/vre-bridge`
  without a work menu and `/projects` with one; `Home::START` for no viewer (AC 1, AC 4).
- [ ] `vre-bridge-server` test: on `/vre-bridge` an RDU session's menu shows **Review queue** without a count and the
  **VRE bridge** entry; the bridge holds no port to the editor (REQ-A.6, AC 4).
- [ ] `vre-bridge-server` test: the next nightly run shows in UTC and in the configured time zone from the schedule's
  own computation (`schedule.rs`), with a fixed `FakeClock` on the day of a DST change, and the nightly-run record's
  date (none written yet, and a written one) (REQ-B.4).
- [ ] `editor-web` `shell.rs` tests: `/` answers Staff only with 303 to `/vre-bridge`, RDU and depositor (also depositor
  in `staff`) with 303 to `/projects`, no session with 303 to `/login` (AC 4); replaces
  `test_root_staff_renders_the_staff_page` (`shell.rs:207`).
- [ ] `editor-web` and `identity-web` Staff tests (`routes.rs:215`, identity `routes.rs:145`; their `NOT_FOR_STAFF`
  assertions at editor `routes.rs:261`, identity `routes.rs:179`, and `deposit-server` `router.rs:252`): the 403 for a
  Staff-only session carries the new `NOT_FOR_STAFF` text and links `/vre-bridge` (both routes tests assert
  `<a href="/"` today); `test_editor_status_pages_link_staff_to_the_start_and_others_to_projects`
  (`shell.rs:222`) updated.
- [ ] `deposit-server` `router.rs` tests: a Staff-only session gets `/vre-bridge` 200 through `build_app`, a
  depositor-only session 403 (REQ-A.8); `test_root_answers_each_role_through_the_live_session` expects the redirect;
  `cross_capability::header_menu` chains the bridge's route paths and loops over menus with `bridge = true`.
- [ ] `deposit-shell`: `Menu` struct, `WorkMenu`, `Menu::new`, `MenuRole` without `Staff`, `Home::BRIDGE`,
  `STAFF_ONLY = "This page is available to DaSCH members only."`, `NOT_FOR_STAFF = "This page is not available to a
  DaSCH member account."`; `header.rs` renders the entry with `aria-current` on `/vre-bridge*`.
- [ ] `editor-web` `handlers/auth.rs` and `identity-web` `handlers/guard.rs`: build `Menu::new` with
  `bridge = groups.has(Staff)` in place of `Menu::for_role`; every other user of the `Menu` enum follows
  (`cross_capability.rs:641`'s menu loop, the `viewer`/`home` uses in `Account` and `SignedIn`, the `.menu.home()`
  calls in identity `handlers/depositors.rs:525` and editor `handlers/review.rs:1108`, the `NOT_FOR_STAFF` uses in
  editor `handlers/projects.rs:120`, `handlers/auth.rs:131` and identity `handlers/guard.rs:92`, and the shell's own
  tests in `components/global/header.rs` (from l.86, `Menu::Staff` at :177) and `view.rs`); grep `Menu::` and
  `MenuRole::Staff` across `areas/deposit` to close the list.
- [ ] `editor-web`: `shell::root` redirects Staff only; `pages/staff.rs` deleted.
- [ ] `areas/deposit/vre-bridge/web/` crate: `page::bridge(...) -> Markup` for active and inactive, over `deposit-shell`
  `view::page` and Mosaic tiles; no axum (enforced by `check-capability-deps.sh`).
- [ ] `vre-bridge-server`: `web.rs` (or `routes.rs`) with `VreBridge::router`, `VreBridge::route_paths`, the `Staff`
  extractor (no session → `login_url(Some(path))` for `GET`, `/login?next=/vre-bridge` for `POST`; capability `no` → 403
  shell page with `STAFF_ONLY` and a refusal log), the page handler; BUILD deps `axum`, `maud`, `vre-bridge-ports`,
  `vre-bridge-web`, `deposit-shell`.
- [ ] `deposit-server` test: a bridge whose build task fails still serves `/vre-bridge` as an inactive page (P23). Seam:
  the fallback is a function of the build task's `JoinError` result (e.g. `bridge_or_inactive(Result<VreBridge,
  JoinError>) -> VreBridge`), tested with a `spawn_blocking` closure that panics; `VreBridge::inactive` and
  `Inactive::NotBuilt` are added in `vre-bridge-server`, and `from_raw`'s exhaustive log `match` on `Inactive`
  (`bridge.rs:100-106`) gains its arm.
- [ ] `deposit-server` test: `/vre-bridge` goes through `page_url`'s normalisation and the OTel layers (its span
  carries the normalised route), pinning the merge order of REQ-A.9.
- [ ] `deposit-server`: build the bridge before `build_app` and keep it, an inactive one if the build task fails
  (P23); `build_app`/`build_router` take the bridge's router (its callers follow: `serve.rs:118`, `router.rs:160`,
  `:169`, `:489`, `:522`, `test_support.rs:103`, `router_google_tests.rs:23`); `page_url.rs` chains its paths; `BUILD.bazel` adds `vre-bridge-ports`; `serve.rs` passes
  `LiveBridgeAuthenticator`, `LiveBridgeDirectory`, `css_href`.
- [ ] `areas/deposit/docs/adr/0007-…`: Staff's first right, the VRE bridge page whole (actions included); `Enforced by:`
  gains the bridge's route test.
- [ ] `areas/deposit/docs/adr/0005-…`: "The bridge has no routes and no `web` crate" rewritten to the shape (views in
  `vre-bridge-web`, routes in `vre-bridge-server` behind the facade, its own `ports` crate); `Enforced by:` gains the
  route test and the `ports`/`web` visibility.
- [ ] Root `docs/adr/0003-one-modulith-per-area.md`: the VRE bridge examples at l.66-67 and l.158 corrected (P7);
  the corrected text names the `Staff` extractor's place (`vre-bridge-server`, behind the facade, since the bridge's
  `web` crate holds views only), so the consumer-builds-its-extractor rule reads as kept.
- [ ] Docs: `areas/deposit/identity/CONTEXT.md` **Staff** (grants the bridge page); `areas/deposit/editor/CLAUDE.md`;
  `docs/src/editor/authentication.md` Authorization (Staff row, `/` redirect, staff page gone, Staff's `Home`);
  `docs/src/editor/routing.md` (the root's answers); `areas/deposit/server/CLAUDE.md` (a third router, bridge built
  before `build_app`); `areas/deposit/vre-bridge/CLAUDE.md` (seven crates, `web`'s role, the page's routes);
  `areas/deposit/vre-bridge/CONTEXT.md` (**account group**, never "group" alone); `docs/src/vre-bridge/operations.md`
  ("It has no routes" goes; a *The page* section: who, where).
- [ ] `ARCH-MAP.md` via `/dune:dune-map`: `vre-bridge-web`, the bridge's routes, `deposit-server → vre-bridge-ports`,
  the shell's menu entry and `STAFF_ONLY`.
- [ ] `eng.yaml` via `/eng:eng-yaml`: the `areas/deposit/vre-bridge/**` binding (P19).
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: Project status on the page

Layer 1. Commit `feat(vre-bridge): show each allowlisted project's state and the pending removals (DEV-8575)`.

### dsp-repository

- [ ] Store test: `Subtrees::token_status` over a fixture reads `Valid`/`Missing`/`Broken` per subtree and never walks a
  generation. `read_tokens` already `stat`s the named generation directory (`token_state`, `store/src/lib.rs:179`: a
  missing one is `Broken(MissingGeneration)`), which REQ-B.5 allows; so the fixture creates the named generation
  directories empty, the project reads online, and the return type carries no sizes, so nothing measures them. A
  token naming a missing generation reads as broken, as `online` reads it.
- [ ] Store test: `Subtrees::pending_removal(allowlist)` lists shortcode directories in either subtree not on the list,
  with whether a token remains; names failing `is_shortcode` are ignored.
- [ ] Server test over a fixture with one project online, one offline, one whose `sync` token names another server, and
  one directory not allowlisted: the page shows each as REQ-B.1 and REQ-B.2 say (AC 5).
- [ ] Server test: rendering while the test holds the lock succeeds and writes no file (directory listings before and
  after equal) (AC 5, REQ-B.5).
- [ ] Server test: an unreadable token shows that project as unreadable and the rest renders (AC 6).
- [ ] Server test: "running now" shows nothing, a nightly run with its current project (gated `FakeClock` holding a
  nightly run mid-way), from `Activity`.
- [ ] Server test: sizes unknown show "not measured".
- [ ] `vre-bridge-store`: `token_status` (over `read_tokens`, P5), `pending_removal` (synchronous; the server calls
  them in `spawn_blocking`).
- [ ] `vre-bridge-server`: `ProjectLedger` (the map moved out of `OtelReport`, P5, its entry gaining the last outcome
  and reason), shared by `OtelReport` and the page; `Activity` set (once the lock is held, P22) and reset by the
  nightly run with a drop guard.
- [ ] `vre-bridge-web`: the project table and pending-removal list (Accessibility table).
- [ ] `areas/deposit/vre-bridge/CONTEXT.md`: **Shipped inputs** and **Refusal** corrected (a missing project directory
  ships nothing; only a missing or non-directory inputs root fails, reason `inputs`).
- [ ] `docs/src/vre-bridge/operations.md` *The page*: what the table shows and where each column comes from.
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 5: Free space on the page and as a gauge

Layer 1. Commit `feat(vre-bridge): show and export the free space of the bridge's locations (DEV-8575)`.

### dsp-repository

- [ ] Store test: `free_space(path)` returns free (`f_bavail`) and total bytes and the device id (`st_dev`) for a temp
  directory (P4); a missing path is an error, not a panic.
- [ ] Server test: locations on one file system are shown once; a location under 20 % free carries the warning badge;
  a location that cannot be read (a path that does not exist, not a permission trick a root runner ignores) shows as
  unreadable while the rest renders (AC 6).
- [ ] Server test: the sampler task updates the ledger and the gauges (free and size) report one point each per location with attribute
  `location` from the fixed set (AC 7); the gauge callback reads memory only (a location deleted after sampling still
  reports the sampled value).
- [ ] `MODULE.bazel`: `crate.spec` for `rustix` with `features = ["fs"]`; `just repin`; lockfiles regenerated, never
  hand-merged. Check that the alias builds, not `@crates//...` (learning
  `crates-hub-aliases-are-manual-wildcard-builds-nothing`): `bazel build @crates//:rustix` and with
  `--platforms=//platforms:linux_x86_64_musl`.
- [ ] `vre-bridge-store` `free_space`; `vre-bridge-server` sampler (60 s, `withhold`, `spawn_blocking`), page section,
  `vre_bridge.location.free` and `vre_bridge.location.size` gauges in `OtelReport::new`'s style.
- [ ] `docs/src/vre-bridge/operations.md`: Metrics table rows, a Suggested alert (free under 20 % of size for 15 min).
- [ ] `grafana-dashboards/vre-bridge/`: unchanged (PRD non-goal); the README names the new metric for a later panel.
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 6: The bridge keeps a history

Layer 2. Commit `feat(vre-bridge,deposit-server): keep a 30-day history of the bridge's runs and refreshes (DEV-8575)`.

### dsp-repository

- [ ] Schema tests (as identity's `schema.rs`): migrations apply to an empty database; idempotent on re-run; the open
  applies exactly the outstanding ones; `test_merged_migrations_are_never_edited` pins 0001's SHA-256; a database at a
  newer `user_version` is refused as unavailable (REQ-C.10).
- [ ] Store tests: append and read back each kind; `prune(now)` deletes rows older than 30 days and keeps the rest;
  `close_interrupted(started_before)` closes open `page` refresh and `nightly_run` rows only, with outcome `interrupted`,
  reason `restart` (P3, REQ-C.8), and leaves an open `page` refresh row and an open `nightly_run` row that began after
  `started_before` open; an open row's end
  update by its `event_key` closes exactly that row; `flush` returns once every sent entry is written.
- [ ] Store test: two connections from two threads (standing in for two processes) both open a fresh file at once
  (`busy_timeout` before `journal_mode`, P2's schema paragraph) and both write under WAL; a writer blocked past
  `busy_timeout` drops its entry and logs, no panic.
- [ ] Server test (P3): with an open `page` refresh row, `operator_refresh` runs on a second bridge over the same file
  and the row stays open; a bridge started while the lock is held still closes rows older than its `from_raw`.
- [ ] Server tests (each event of REQ-C.2 appends one row with its trigger; AC 8): a nightly run's refresh
  (`nightly`), a withdrawal, a failed removal, a nightly run's start and end, each with P3's trigger for its kind; the
  account id is absent for these. A nightly run that returns early after its row is inserted still sets `ended_at`.
- [ ] Server test: entries older than 30 days are gone after a nightly run (AC 9).
- [ ] Server test: `last_check` after a rebuilt bridge comes from the history when later than the token's write time
  (AC 9, REQ-C.9, P18).
- [ ] Server test: with the history file unusable (a directory where `vre-bridge.sqlite` should be, which fails as
  root too, unlike a mode-`0500` directory), a nightly run's refreshes go on, the page says the history is unavailable
  (AC 10). The same fixture in a `deposit-server` router test shows the app still serving (AC 10's last clause).
- [ ] `deposit-server` test (`tests/vre_bridge.rs`): the operator's refresh appends one row with trigger `operator`, no
  account id, and its exit status is unchanged with the file locked by another connection (AC 9, REQ-C.2a).
- [ ] `deposit-server` test: with `EDITOR_DB_DIR` unset no file is created and the page says there is no history
  (REQ-C.7).
- [ ] `RefreshReport` gains `trigger: Trigger` (`Nightly`, `Page`, `Operator`; P21) and `event_key: Option<EventKey>`
  (P3; `None` until Phase 9's page refresh sets it); `refresh_guarded` and `Refresher::refresh` take the trigger as a
  parameter, never derived from `operator`, which a page refresh also sets (Phase 9); `LogReport`'s `refresh ended`
  line carries `vre_bridge.trigger`; `OtelReport` adds the `trigger` attribute to `vre_bridge.refresh.outcomes` (P17);
  the dashboard JSON's queries and operations.md's Suggested alerts checked to sum over it.
- [ ] `vre-bridge-store` `history` module: schema, migrations in `store/src/history/migrations/`, `compile_data`, the
  writer thread and channel (every write in `BEGIN IMMEDIATE`, P2), `event_key` and `flush` (P3), `prune`,
  `close_interrupted`, reads; BUILD deps `rusqlite` (dev: `sha2`).
- [ ] `vre-bridge-server`: `HistoryReport` composed with `OtelReport` (a `Reports` fan-out), nightly start/end rows,
  removal rows, the start-time sweep (in `start()`'s task before the lock attempt, P3) and `last_check` seeding
  before `report_online`, prune at the nightly run's start; the `History` handle on `VreBridge`, outside `Active`.
- [ ] `vre-bridge-web`: one line on the page stating the history's state ("history unavailable", "no history is
  kept: `EDITOR_DB_DIR` is unset"), so this phase's AC 10 and REQ-C.7 tests have text to assert; Phase 7 adds the
  list beneath it.
- [ ] `VreBridge::from_raw(raw, meter, history: Option<PathBuf>)`; `deposit-server` `serve.rs:126`, `cli.rs:98` and the
  `config.rs` test (`:1414`) pass `<EDITOR_DB_DIR>/vre-bridge.sqlite` or `None`; the bridge's own callers follow
  (`bridge_tests.rs:20`, `report_tests.rs:143`, `tests/refresh_0803.rs:136`) and the test constructor
  `VreBridge::with_parts` (`bridge.rs:114`) takes an `Option<History>` too; the operator's process
  flushes the writer with a 2 s bound.
- [ ] Root `docs/adr/0001-bazel-builds-the-monorepo.md`: its "`rusqlite` 0.38 pin" corrected to 0.40, as
  `MODULE.bazel:199` pins it (a fact, read by whoever adds the next SQLite user).
- [ ] `areas/deposit/vre-bridge/CLAUDE.md`: the store's rule now "synchronous: `std::fs` and the history's SQLite
  connection" (P2); the history in *Reporting*.
- [ ] `areas/deposit/vre-bridge/CONTEXT.md`: **History**, **Trigger**.
- [ ] `areas/deposit/docs/adr/0005-…`: "the Ready tokens are the bridge's only state … lock file and the date of its
  last nightly run" gains the history file, its 30 days and why (account ids); Considered Options gains Grafana as the
  page's source (rejected).
- [ ] `docs/src/vre-bridge/operations.md`: the history file, its retention, the operator's refresh writing to it,
  "unavailable" and what to do.
- [ ] `ARCH-MAP.md` via `/dune:dune-map`: the bridge's durable state gains `vre-bridge.sqlite`.
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 7: The history on the page

Layer 2. Commit `feat(vre-bridge): show the bridge's history, paged and filterable by project (DEV-8575)`.

### dsp-repository

- [ ] Server test: the page shows the latest 20 entries newest first; `/vre-bridge/history` pages by 50 with stable
  order; `project=0803` filters and hides project-less rows; a malformed `project` is 404; a page past the end is empty
  with a link to the first (REQ-C.4, P8); the filter offers "All projects", the effective allowlist and the history's
  other projects (a withdrawn project stays filterable).
- [ ] Server test: names come through the `Directory` port; an id the directory omits shows "a removed account"; a
  directory that fails shows the ids' rows with "name unavailable" (REQ-C.3).
- [ ] Server test: after a rebuilt bridge with a history, B.1's last outcome comes from the history (P5).
- [ ] Server test: an inactive bridge with a history shows the history beneath its reason (REQ-A.10's last clause).
- [ ] Server test: titles "VRE bridge history" and, filtered, "VRE bridge history: 0803"; one `h1` each.
- [ ] Route-table and `GET`-only expectations for `/vre-bridge/history` (Phase 3's test grows).
- [ ] `vre-bridge-web`: history section and page, filter form, pager (Accessibility table).
- [ ] `vre-bridge-server`: the history handler, reads in `spawn_blocking`; at start, the ledger's last outcome and
  reason seeded from each project's latest `refresh` row (beside Phase 6's `last_check` seeding).
- [ ] `docs/src/vre-bridge/operations.md` *The page*: the history view.
- [ ] Run `just test`; it passes (Bazel reruns only the tests whose inputs changed).
- [ ] Run `just check`; it passes.
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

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

Layer 3. Commit `feat(vre-bridge): refresh one project from the page (DEV-8575)`.

### dsp-repository

- [ ] Server test (AC 11): with the lock free, a `POST` answers 303 at once, runs one forced refresh (`operator = true`)
  through `refresh_guarded`, and the page shows it running (project, member, start) with no Refresh button until it ends
  (`FakeVre` has no gated play today: `test_support.rs` gains one, e.g. a play that blocks until the test releases it).
- [ ] Server test (P22): with a gated page refresh running, the nightly run's time comes; the run waits for the lock,
  `Activity` stays `Page`, no `nightly_run` row is written until the run holds the lock, and the run then proceeds once.
- [ ] Server test: with the lock held (the test holds it) nothing starts and the page says a nightly run or another
  refresh holds it (409) (REQ-D1.3); the Danger alert is the first element of `main` after the `h1`.
- [ ] Server test: the started redirect lands on `/vre-bridge?notice=started` and shows the Success alert; an unknown
  `notice` value shows none. While `Activity` is `Nightly`, no row has a Refresh button and the "running now" section
  says why. When the task ends, the lock is released before `Activity` reads idle (a `POST` right after idle starts).
- [ ] Server test: a busy dump slot ends it at once as `Failed(Busy)` (REQ-D1.2), and its history row is closed with
  that outcome, not left open.
- [ ] Server test: inactive bridge and a well-formed shortcode not allowlisted re-render with the reason, 409; a
  malformed segment 404 (REQ-D1.6, P9).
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
- [ ] `vre-bridge-web`: the row's Refresh button, the running state, the result alerts.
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

### dsp-repository

- [ ] Core test: `EDITOR_VRE_BRIDGE_OVERRIDES` parses `on` in any case as on; unset and empty as off; another value as
  unrecognised (off). Server test: `from_raw` logs one warning naming the variable for unrecognised, none otherwise
  (P13).
- [ ] `deposit-server` `config.rs` test table: the new variable passes through.
- [ ] Server test (AC 13): with the setting off, every override route answers 404 for `GET` and `POST` for every
  account kind, signed out included, is absent from `route_paths()`, and the page shows no override control (P8).
- [ ] Server tests (AC 14): with it on, add, remove and server change each change what the next nightly run reads (fake
  `Vre`, gated `FakeClock`); a fully configured server the environment does not use is selectable; an unknown or partly
  configured server, a bad shortcode, a DaTEI project without an IIIF base and an emptying change are refused with the
  page re-rendered, 409, at the confirm `GET` and at the `POST`: the Danger alert always, the shortcode or server
  field's `.error()` when that field is at fault (P9); an applied delta lands on `?notice=applied`, a no-op on
  `?notice=unchanged`; the confirmation's title is "Confirm override".
- [ ] Server test: the banner lists each difference in P15's vocabulary, the full target value, the variable, the host
  variable, the `deposit` stack and both host_vars files; a net-zero sequence shows no banner; it shows on every bridge
  page.
- [ ] Server test (AC 15): a bridge built again from the same settings (`from_raw` twice on one cloned `RawSettings`) has
  no overrides.
- [ ] Rendering test (AC 16): each confirmation states its public effect (REQ-D2.10's four points) and the restart
  revert, with P16's branches.
- [ ] Server tests: an inactive bridge refuses every override (REQ-D2.9); two members' deltas both apply (no lost
  update); each change logs `auth.subject` with no address and appends an `override` row with the account id
  (REQ-D2.8); with no history the override applies and logs the same (P1).
- [ ] Route-table, CSRF and `GET`-changes-nothing expectations for the override routes.
- [ ] Mosaic test (`modules/mosaic/tiles/src/components/form/textarea/mod.rs`): `.readonly()` renders `readonly` and
  never `disabled`; then the setter, and the playground's textarea showcase (`playground/src/showcase/textarea.rs`)
  gains a read-only example (P15). Run `bazel test //modules/mosaic/tiles/...` while iterating.
- [ ] Banner uses `copy_button` beside the readonly textarea; the CSP test at `router.rs:506` stays as the guard that
  the tile's inline handler keeps running (P15).
- [ ] Server tests: a confirm whose state changed before its `POST` (another member's delta in between) re-renders with
  the current reason, 409; a page refresh in flight finishes when an override removes its project.
- [ ] `vre-bridge-core` `RawSettings.overrides` and its parse; `deposit-server` `VreBridgeConfig` and
  `vre_bridge_settings` line (`areas/deposit/vre-bridge/CLAUDE.md`'s path for a new variable).
- [ ] `vre-bridge-server`: confirm and apply handlers; `vre-bridge-web`: forms, confirmation pages, banner.
- [ ] The operator's refresh unchanged (reads the environment only); a test that it ignores an override is not possible
  across processes, so `operations.md` states it (REQ-D2.11).
- [ ] `areas/deposit/docs/adr/0005-…`: "The allowlist and the servers are `deposit-server`'s environment" gains the
  environment as source of truth and in-memory overrides lost at restart; Considered Options gains a persistent override
  store (rejected).
- [ ] `areas/deposit/vre-bridge/CONTEXT.md`: **Override**, **Effective allowlist**; `CLAUDE.md`: the effective allowlist.
- [ ] `docs/src/vre-bridge/operations.md`: the overrides, `EDITOR_VRE_BRIDGE_OVERRIDES` in *Settings*, the banner and
  how to make a change lasting, stage reverting at every merge to `main`, the operator's refresh not seeing overrides.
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
`just test-a11y-editor`), since the shell menu and `/` change; `eng:test-browser` on the binary with a Staff-only, an
RDU and a depositor session against a fixture bridge, covering the keyboard path, contrast pairs and reflow in the
Accessibility section.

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
- [ ] Accessibility: on `/vre-bridge` a keyboard-only pass reaches the menu, every Refresh button, the history filter,
  the pager and (overrides on) the override forms and the banner's textarea and Copy, with visible focus throughout; the
  page, history page and a confirmation each have a distinct `<title>` and one `h1`; at 320 px and 400 % zoom only tables
  scroll horizontally, inside their container (`eng:test-browser` Phase 5.1).
- [ ] `just check && just test` passes on each layer's head; `just commit-lint <parent>` passes per layer.

## Dependencies & Risks

- **#701 in review.** The stack sits on its head; a change there means a restack. #701 itself is never changed here.
- **Design prerequisite:** UI design context was not finalized before planning (no Claude Design pass; hands-off run).
  Implementation may need revision after a design review; the plan stays within Mosaic and the shell's patterns.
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
| Menu reshaping breaks editor or identity headers | M | M | Shell tests, both Staff tests, `header_menu`, E2E in the final review |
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
  101); `shell/src/lib.rs` (`RDU_ONLY` 26, `NOT_FOR_STAFF` 28); `shell/src/components/impact_card.rs`;
  `identity/web/src/pages/depositors.rs` (`confirm_removal` 300, the confirmation pattern).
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
