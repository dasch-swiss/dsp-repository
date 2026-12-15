---
title: "VRE bridge: an admin page for DaSCH members"
date: 2026-12-15
author: "Balduin Landolt"
status: draft
repositories:
  - dsp-repository
  - ops-deploy
---

# VRE bridge: an admin page for DaSCH members

## Normative sources

In precedence order:

1. **The live ADRs**, as rewritten by the changes this PRD calls for (Decisions to record): root ADR-0003 (one
   modulith per area, consumer-defined ports), `areas/deposit/ADR-0005` (the VRE bridge), `areas/deposit/ADR-0006`
   (Google sign-in) and the new `areas/deposit/ADR-0007` (access is group membership).
2. **The VRE bridge PRD**, `docs/specs/2026-11-19-vre-bridge/01-vre-bridge-PRD.md`, for everything the bridge
   does that this PRD does not change: what a refresh is, the lock, the nightly run, removal.
3. **This PRD** governs the page: what it shows, who may use it, what its actions do, and the history it keeps.
4. **The approved design** governs how the pages look and what each one carries (see *Design*). Where it and a
   requirement below disagree on what a page shows, the requirement wins only where *Design* lists the difference.

## Design

The owner approved a design on 2026-12-15: the Claude Design canvas <https://claude.ai/artifact/Ue5rSXyuFxkrGHDTpyysqE>,
whose source files are in this folder's `design/`. They are the normative look of every bridge page and of the
editor header's cross-link:

| File | Shows |
|---|---|
| `design/Main.dc.html` | Status page, idle and (interactive) a refresh just started |
| `design/Refreshing.dc.html` | Status page while a page refresh runs, storage nearly full |
| `design/History.dc.html` | History page with the project filter |
| `design/Inactive.dc.html` | The inactive bridge (REQ-A.10) |
| `design/Forbidden.dc.html` | The 403 for a depositor-only account (REQ-A.5) |
| `design/Overrides.dc.html` | Overrides page with the drift banner (REQ-D2.1, REQ-D2.7) |
| `design/ConfirmOverride.dc.html` | An override's confirmation (REQ-D2.10) |
| `design/EditorHeader.dc.html` | The editor header's quiet **VRE Bridge** link (REQ-A.6) |
| `design/Refused.dc.html` | **Superseded**: a refused refresh is a one-line notice on the status page (REQ-D1.3) |

`design/canvas.json` places the artboards; `design/mosaic-tiles.css` writes out the shell and the Mosaic tiles over the
DPE tokens for the canvas only. Names, sizes and times in the files are invented. The pages carry what the design
shows and no explanatory text beyond it. Where the design and this PRD differ, the PRD's reading is:

- `Refused.dc.html` is superseded by REQ-D1.3's notice.
- The muted line under the projects table in `Main.dc.html` and `Refreshing.dc.html` ("0854 is no longer
  allowlisted; its data is being removed") is not built: pending removals are off the page (REQ-B.2).
- The 403 and 404 bodies are the shell's status pages (`deposit_shell::pages`), whose heading is the shell's, not
  the design's "No access".
- The drift banner also lists the differences, in REQ-D2.7's wording, which the design's banner leaves out.
- States the design does not draw take the least text: a refused override re-renders the Overrides page with a
  one-line Danger alert and the field's error; an "Add or move" that changes nothing returns to it with "Nothing
  changed."; a missing history is one line in place of the history's table.

## Context

The VRE bridge (`areas/deposit/vre-bridge/`) runs inside `deposit-server` and fills the Access Area's `sync` and
`media` stand-ins from the VRE, per allowlisted project, once a night (`docs/src/vre-bridge/operations.md`). Today
there are three ways to see or steer it, and each needs someone with access to the servers or to Grafana:

- **What is online** is in the gauges `vre_bridge.project.*` and the `refresh ended` log lines, read through the
  Grafana dashboard **VRE Bridge** (`grafana-dashboards/vre-bridge/`). The gauges are fed from an in-memory map in
  `OtelReport` (`server/src/report.rs`), set from the Ready tokens at start and before each nightly run
  (`Subtrees::online`, `store/src/online.rs`) and moved on by each refresh report. `last_check` lives in memory only
  and restarts from the token's write time.
- **A refresh on demand** is the operator's refresh, `docker exec <container> /app/deposit-server
  vre-bridge-refresh <SHORTCODE>` (`VreBridge::operator_refresh`, `server/src/bridge.rs`): a second process that
  takes the lock without waiting (exit `75` when it is held), forces the refresh, gives up at once on a busy dump
  slot, and writes its outcome line to the `docker exec` output only, not to the container's log.
- **What is refreshed, and from which server**, is `EDITOR_VRE_BRIDGE_ALLOWLIST` and its siblings, set per
  deployment in ops-deploy's `deposit` stack (host_vars `deposit-stage-01.yml`, `deposit-prod-01.yml`). A change is
  an ops-deploy pull request and a deploy.

Nothing records what happened when, beyond log retention: there is no record of nightly runs, removals or who
started a refresh. Nothing alerts on the bridge's disks; the `bridge` dataset has a 10 GiB quota.

Since #701 (`areas/deposit/ADR-0006`), every DaSCH member can sign in with Google and has an account in the
`staff` group, and RDU counts as Staff (`identity_core::records::Groups::has`). `staff` alone grants nothing yet:
an account whose only group is `staff` reaches `/`, which says the editor has nothing for it
(`editor-web` `pages/staff.rs`), and `/logout`; every other route answers it with the 403 page carrying
`deposit_shell::NOT_FOR_STAFF`. This PRD gives Staff its first right.

### What exists to build on (verified 2026-12-15 against this branch)

- **Facade and parts.** `VreBridge` holds `State::Active(Arc<Active>)` or `State::Inactive(Inactive)`; `Active`
  holds the `Refresher`, the `Report`, an `Arc<Settings>`, the `Subtrees`, the `Clock` and the time zone. The
  allowlist is read from `Arc<Settings>` (`Active::shortcodes`, `Active::entry`, `nightly.rs`'s `refresh_all`):
  immutable after `from_raw`.
- **Servers.** `Settings::parse` keeps only the servers an allowlist entry names (`parse_servers`,
  `core/src/settings.rs`: "A configured server no allowlist entry names is not kept"), and `servers()` in
  `bridge.rs` builds a client, reading the signing key, for each kept server only.
- **The lock** is `flock` on an open file description (`store/src/lock.rs`), so a second `try_acquire` in the same
  process conflicts with the first. Every refresh runs through `Active::refresh_guarded`, in a spawned task
  wrapped in `withhold`, awaited and never aborted.
- **A forced refresh** (`decide`, `core/src/decide.rs`) happens when a token is missing or broken, names another
  server than the allowlist entry, or records another format, transformation or inputs digest, or when the
  caller says `operator = true`.
- **Removal** (`nightly.rs` `prepare`, `Subtrees::remove_unlisted`): only in a nightly run, only for a non-empty
  allowlist; a withdrawn project's tokens go in one run, `sync`'s first, its directories in a later run once it
  had no token when that run began.
- **Reports.** `Report::refresh(&RefreshReport)` carries project, server, outcome, duration, end time and sizes;
  it carries no trigger. A removal is reported with `server = None`.
- **Shipped inputs.** A missing `inputs/<shortcode>/` digests as the empty sequence
  (`core/src/digest_tests.rs::test_inputs_digest_missing_directory_is_empty_sequence_digest`; `refresh.rs`
  `Refresher::start`); only a missing or non-directory inputs root fails the project, with reason `inputs`.
- **Accounts.** `editor-ports` declares `Actor` (account id, display name, `Groups`, assigned shortcodes, session
  deadline) and `Authenticator`; `identity-store`'s `LiveAuthenticator` (`store/src/live.rs`) implements it over
  `session::current`. The editor's extractors (`editor-web` `handlers/auth.rs`) yield only `rdu` or `depositor`
  accounts; `/` alone takes `Option<AnyAccount>`. The shell's `Menu` is chosen by one `MenuRole`
  (`Depositor`, `Rdu`, `Staff`), so an account in `depositor` and `staff` gets the depositor menu.
- **Assembly.** `deposit-server`'s `build_app(identity, editor, …)` merges two routers inside the OTel layers and
  wraps everything in `csrf::require_same_origin` (`router.rs`); `page_url.rs` normalises `page.url` from both web
  crates' `route_paths()`. Each capability's route table has a Staff test that fails for a route with no Staff
  expectation (`test_every_editor_route_refuses_a_staff_session_with_the_403_page`, and identity's twin).
- **Deployment** (from ops-tf and ops-deploy; not checked on the hosts): one VM per environment, a Docker Swarm
  stack with one `deposit` replica, deployed stop-first. ZFS datasets via virtiofs: `db` (10 GiB; `EDITOR_DB_DIR`,
  holding `identity.sqlite`, `editor.sqlite`, the lock file and `<lock>.nightly`), `bridge` (10 GiB; `sync` and
  `media`, mounted read-only by the repository VM's `access-server`) and `bridge_work` (5 GiB, disposable). Stage:
  servers `stage` and `rdu-31`, allowlist `0803=stage,081C=stage,0868=stage,083C=rdu-31`. Prod: server `prod`,
  allowlist `0803=prod,081C=prod,0868=prod`. Nightly run at 06:00 UTC on both; `MAX_UNPACKED_BYTES` 2 GiB.

## Goals

- A DaSCH member sees, without server access or Grafana, what each allowlisted project has online, from which
  server, how big it is, how much room is left, and what the bridge did when.
- A DaSCH member refreshes one allowlisted project from the page, with the operator's refresh's semantics, and
  sees whether it is running.
- On a deployment that enables it, a DaSCH member changes the allowlist for the running process, sees at once
  that the running configuration differs from the environment, and gets the exact values to make the change
  lasting through ops-deploy.
- Staff's rights are granted per group through one function per capability, so a finer split later is a change
  to those functions, not to every route.

## Non-goals

- **A persistent configuration store as source of truth.** The environment (`EDITOR_VRE_BRIDGE_*`, ops-deploy)
  stays the source of truth. Overrides live in memory and are lost at restart.
- **Overriding anything but the allowlist and a project's server.** Never servers, base URLs, key ids, key files,
  paths, time limits, caps, the nightly time or the service name.
- **Roles beside groups.** Every Staff member gets the whole page. Roles come back when a capability needs a right
  not every member of a group should hold (`areas/deposit/ADR-0007`, Considered Options).
- **Grafana or Loki as the page's source.** The page reads the bridge's own state and its own history database.
  The dashboard stays as it is.
- **Overrides on prod now.** The setting that enables them is off on prod; turning it on later is an ops-deploy
  change.
- **A minimum interval between refreshes.** The race it would guard against is removed at its source instead
  (REQ-D1.10).
- **Live updates.** The page shows the state when it is rendered; reloading shows the next one.
- **Cancelling a running refresh.** A refresh is never aborted (`areas/deposit/vre-bridge/CLAUDE.md`).
- **A page for depositors.** An account that is not Staff gets the 403 page.

## Users

| Who | Groups | Sees the page | Uses its actions | Home (`/` and the status pages' link) |
|---|---|---|---|---|
| DaSCH member | `staff` only | Yes | Yes | `/vre-bridge` |
| RDU member | `rdu` (counts as `staff`) | Yes | Yes | `/projects` |
| Depositor who is a DaSCH member | `depositor` and `staff` | Yes | Yes | `/projects` |
| Depositor | `depositor` only | No: 403 page | No | `/projects` |
| Signed out | none | No: sign-in, then back | No | `/login` |

User-facing text says **DaSCH member**; **Staff** is the group's name in code.

## Shape

The page belongs to the VRE bridge capability, not to the editor or identity. ADR-0003 fixes how a capability
with a `server` crate gets a page:

- **`vre-bridge-web`** (new, `areas/deposit/vre-bridge/web/`): the views, `fn(...) -> Markup`, over
  `deposit-shell` and `mosaic-tiles`, with no web framework (ADR-0003: a `web` crate beside a `server` crate holds
  views only).
- **`vre-bridge-ports`** (new, `areas/deposit/vre-bridge/ports/`): what the bridge asks of identity, declared by the
  bridge: a principal DTO (account id, display name, groups, session deadline) and an authenticator port, and a
  directory port for the names behind account ids in the history. `std` only (ADR-0003).
- **`identity-store`** implements both, beside `LiveAuthenticator` and `LiveUserDirectory`, as
  `LiveBridgeAuthenticator` and `LiveBridgeDirectory` (names to the plan), depending on `vre-bridge-ports` alone.
- **`vre-bridge-server`** gains the routes, the handlers and the extractor over the port, behind the `VreBridge`
  facade (`VreBridge::router`, `VreBridge::route_paths`). `deposit-server` keeps depending on `vre-bridge-server`
  alone, plus `vre-bridge-ports` to inject the adapter.
- **The history** is a SQLite file the bridge owns, written by `vre-bridge-store`, the bridge's `store` role.

ADR-0003 stays as it is: the routes are in the entry crate, and the composition root depends on no `web` crate
beside a `server` crate.

**The bridge is its own product.** Its pages are not part of the metadata editor: they carry their own header
(DaSCH logo, **DaSCH VRE Bridge**, the navigation Status, History and, where overrides are on, Overrides, then the
account's name and Sign out) and a minimal footer (the legal links and the version), never the **DaSCH Metadata
Editor** header or its menu. It is served by the same `deposit-server`, on the same host under `/vre-bridge`, behind
the same sign-in. Both headers come from `deposit-shell`, the area's one shell (`areas/deposit/ADR-0004`); each
links quietly to the other product for an account that may use it (REQ-A.6).

## Requirements

Requirements use EARS forms. Groups A to E ship as three stacked PRs: **PR 1** holds A, B, C and E's parts that
apply; **PR 2** adds D1; **PR 3** adds D2. Group C (history) is separable: if it proves costly it moves to a
fourth PR on top, and every other requirement holds without it (see *If the history is postponed*).

### A. Access and placement

- **REQ-A.1 (Ubiquitous):** The pages shall be served by `deposit-server` under `/vre-bridge`, on the editor's host,
  in the bridge's own header and footer from the area's shell (*Shape*), never in the editor's header. Their `h1`s and
  titles name the page (**Status**, **History**, **Overrides**); the header names the bridge, and each `<title>` ends
  in " — DaSCH VRE Bridge".
- **REQ-A.2 (Ubiquitous):** Whether an account may see the page, refresh a project and change an override shall
  each be decided by one function of the account's groups, named for the capability (indicatively
  `may_see_bridge`, `may_refresh`, `may_override`), in `vre-bridge-ports` beside the principal, in the way
  `Actor::may_reach` decides project access. Each answers `groups.has(Staff)` today. No handler asks a group
  directly.
- **REQ-A.3 (Ubiquitous):** The bridge shall learn who is asking only through its own authenticator port; no bridge
  crate reads a session, cookie or identity table (ADR-0003, root ADR-0013's third clause).
- **REQ-A.4 (Event-driven):** When a request without a live session reaches a page route, the bridge shall redirect
  to `/login` with the path as `next` (`deposit_shell::sign_in::login_url`), as the editor does.
- **REQ-A.5 (Event-driven):** When a live session whose capability function answers no reaches a bridge route,
  the bridge shall answer with the shell's 403 page in the bridge's header (no navigation; `Forbidden.dc.html`),
  carrying a new constant (indicatively
  `deposit_shell::STAFF_ONLY`, "This page is available to DaSCH members only."), and log the refusal with
  `auth.subject` and `auth.groups`.
- **REQ-A.6 (Ubiquitous):** The two headers shall link to each other quietly, outside their menus:
  - The editor's header shall show a quiet link **VRE Bridge** to `/vre-bridge` on its right, set apart from the
    editor's menu entries, to every account in `staff` (`has(Staff)`): Staff only, RDU, and a depositor in `staff`.
    The editor's menu entries do not change.
  - The bridge's header shall show a quiet link **Metadata Editor** to every account that also has editor access
    (in `rdu` or `depositor`), decided by one function in `vre-bridge-ports` beside the capability functions.
  - The bridge's header carries no editor menu entry, so no review-queue count; the bridge gets no port to the
    editor.
- **REQ-A.7 (Ubiquitous):** The bridge page shall be the home of an account whose only group is `staff`:
  - `/` shall answer such an account with 303 to `/vre-bridge`, as it answers RDU and depositors with 303 to
    `/projects`; the staff page (`editor-web` `pages/staff.rs`) goes.
  - Its `Home` (`deposit_shell::view::Home`, the link on the 403 and 404 pages) shall be `/vre-bridge`, labelled
    for the bridge page; a page rendered with no viewer keeps linking `/`.
  - `deposit_shell::NOT_FOR_STAFF`, the 403 text for a Staff-only account on an editor or identity route, shall stop
    claiming there is nothing for a DaSCH member (indicatively "This page is not available to a DaSCH member
    account.").
  - The redirect never lands on nothing: an inactive bridge's page renders (REQ-A.10).
- **REQ-A.8 (Ubiquitous):** The bridge's route table shall have a test that fails for a route with no stated
  expectation per account kind (Staff only, RDU, depositor in `staff`, depositor only, signed out), in the manner of
  the editor's and identity's Staff tests. `deposit-server`'s router tests shall show a Staff-only session reaching
  `/vre-bridge` through the assembled app, and a depositor-only session refused there.
- **REQ-A.9 (Ubiquitous):** The bridge's routes shall be merged in `build_router`, before the body limit, the OTel
  layers and `keep_callback_query_out_of_spans`, so they are traced and under `csrf::require_same_origin`; and
  `page_url.rs` shall normalise them from the bridge's `route_paths()`.
- **REQ-A.10 (State-driven):** While the bridge is inactive, the status page shall render with status 200, its `h1`
  saying that the bridge is inactive, the `Inactive` reason beneath it (not configured, or the configuration error
  naming the variable) and a link to the history, show no project table, and refuse every action (REQ-D1.6,
  REQ-D2.9). The history page, where there is a history, still shows it.

### B. Status (PR 1)

- **REQ-B.1 (Ubiquitous):** The status page shall list each project on the effective allowlist, in allowlist order,
  in a table of six columns (`Main.dc.html`): the project; its allowlist server; its state (**Online** when both
  tokens are valid and name one generation, as `Subtrees::online` decides, else **Offline**; **Refreshing** while
  a refresh of it runs; **Unreadable** for REQ-B.6), with the last outcome beneath it as one line only when that
  outcome was a failure or a refusal ("Last refresh failed: unreachable"); when it was last updated (the last
  write as the gauges define it), relative ("4 hours ago") with the exact UTC time on hover, or "Never"; its total
  size online (`sync` and `media` together), "None" when nothing is online; and a **Refresh** button (REQ-D1).
  The generation, T, the server the token records, the last check and the per-location sizes are not shown; the
  gauges, the logs and the history keep what they keep today.
- **REQ-B.2:** Withdrawn. Pending removals are not shown; the nightly run's removal and its history entries are
  unchanged.
- **REQ-B.3 (Ubiquitous):** The status page shall show the space of the file system holding `sync` and `media` as one
  bar with "*used* of *total* used" beside it, from `statvfs` (used is total less what an unprivileged process may
  still write), tinted as a warning under a threshold (indicatively 20 % free). Should `sync` and `media` lie on two
  file systems, the bar shows the fuller one. The work directory is not on the page; its space is in the gauge
  (REQ-B.7).
- **REQ-B.4 (Ubiquitous):** Above the table, the status page shall show one summary line: whether the bridge is
  active, the next nightly run's time in UTC with the time in the configured time zone on hover, and the storage
  bar (REQ-B.3). While something runs it shall show one line beneath: a page refresh ("Refreshing 0803 since 10:42
  UTC (Lea Meier). Refresh is available again when it ends.") or a nightly run (with its current project when
  known). The date in the nightly-run record is not shown.
- **REQ-B.4a (Ubiquitous):** Beneath the table, the status page shall show the latest five history entries in the
  history page's four columns (REQ-C.4) and a link to the history page; without a history it says in one line that
  the history is unavailable or not kept (REQ-C.6, REQ-C.7).
- **REQ-B.5 (Ubiquitous):** Rendering the page shall not take the lock, write any file, or walk a generation. Sizes
  come from the in-memory state the gauges already read; a project whose sizes are unknown shows "Not measured".
  Token reads and `statvfs` are blocking and run in `spawn_blocking`.
- **REQ-B.6 (Unwanted-behaviour):** If a token or a file system cannot be read, then the page shall show that item
  as unreadable and render the rest.
- **REQ-B.7 (Ubiquitous):** The bridge shall export the free space as an OTel gauge beside the existing ones
  (indicatively `vre_bridge.location.free`, unit `By`, attribute `location` = `sync`, `media`, `work`), and
  operations.md's Metrics table and Suggested alerts shall list it.

### C. History (PR 1; separable)

- **REQ-C.1 (Ubiquitous):** The bridge shall keep a history in a SQLite file of its own,
  `<EDITOR_DB_DIR>/vre-bridge.sqlite`, beside identity's and the editor's, and never in a subtree, the work
  directory or the `bridge` dataset.
- **REQ-C.2 (Event-driven):** When a refresh ends, a project is withdrawn, a removal fails, a nightly run starts or
  ends, a page refresh is asked for (started or refused), or an override changes, the bridge shall append one entry
  with the time, the kind, the project where there is one, the server, the outcome and reason, the duration and the
  sizes where the report has them, the trigger (`nightly`, `page`, `operator`, `start`), and the account id of the
  member who asked, where one did.
- **REQ-C.2a (Event-driven):** When the operator's refresh (`deposit-server vre-bridge-refresh`, a second process
  in the same container) ends, it shall append its entry to the same file, with trigger `operator` and no account
  id. SQLite's WAL mode admits the two processes; a busy file does not change the refresh's exit status.
- **REQ-C.3 (Ubiquitous):** An entry shall hold an account id, never an address or a display name. The page shall
  show names through the bridge's directory port, and "a removed account" for an id identity no longer knows.
- **REQ-C.4 (Ubiquitous):** The history page (`History.dc.html`) shall show the history newest first in four columns:
  when (UTC), the project (blank for an entry with none), what happened (one phrase from a fixed vocabulary, a
  failure or refusal in the danger colour), and by whom (the member's name, "Nightly run" or "Operator"). It is
  paged with one link, "Older entries", shown only when older entries exist, and filtered by project through a
  compact select and a **Filter** button beside the `h1`, which reads "History: 0803" while filtered.
- **REQ-C.5 (Ubiquitous):** The bridge shall delete entries older than 30 days, at the start of each nightly run.
  The bound is for the account ids the entries hold; space is not the reason.
- **REQ-C.6 (Unwanted-behaviour):** If the history cannot be opened or written, then the bridge shall log it, go on
  refreshing, and the page shall say the history is unavailable. The history never stops or delays the bridge or
  `deposit-server` (`areas/deposit/ADR-0005`'s last clause).
- **REQ-C.7 (Ubiquitous):** `deposit-server` shall pass the history's path to the bridge as
  `<EDITOR_DB_DIR>/vre-bridge.sqlite`; no new setting. While `EDITOR_DB_DIR` is unset, the bridge shall keep no
  history and the page shall say so.
- **REQ-C.8 (Event-driven):** When the bridge starts, it shall close every entry of a page refresh that has no end
  as "interrupted by a restart".
- **REQ-C.9 (Ubiquitous):** `last_check` shall be read from the history at start where it is later than the
  token's write time, so the gauge and the page survive a restart (within the 30 days kept).
- **REQ-C.10 (Ubiquitous):** The history's schema shall be versioned and migrated forward only, with the merged
  migrations' hashes pinned, as identity's and the editor's stores do.

### D1. Refresh from the page (PR 2)

- **REQ-D1.1 (Event-driven):** When a member with `may_refresh` posts a refresh of an effectively allowlisted
  project, the bridge shall try the lock without waiting and, holding it, run one forced refresh (`operator =
  true`) of that project's effective entry in a background task in the server process, and answer at once with a
  redirect to the status page, which shows the refresh running (REQ-D1.4); no other notice.
- **REQ-D1.2 (Ubiquitous):** The refresh shall have the operator's refresh's semantics: lock taken without waiting,
  a busy dump slot reported at once as `Failed(Busy)`, the task run through `Active::refresh_guarded`, never
  aborted, a panic reported as `Failed(Internal)`.
- **REQ-D1.3 (Unwanted-behaviour):** If the lock is held, then the bridge shall start nothing and redirect to the
  status page, which shows a one-line notice that the refresh of that project was not started because a nightly run
  or another refresh is running. No page of its own (`Refused.dc.html` is superseded).
- **REQ-D1.4 (State-driven):** While a page refresh or a nightly run runs, the status page shall show its line
  (REQ-B.4) and the running project's state as **Refreshing**, and offer no Refresh button in any row (the lock is
  one for all projects).
- **REQ-D1.5 (Ubiquitous):** The bridge shall set no minimum interval between refreshes of one project; REQ-D1.10
  makes two refreshes in a row safe for readers.
- **REQ-D1.6 (Unwanted-behaviour):** If the bridge is inactive or the shortcode is not effectively allowlisted,
  then the bridge shall start nothing and redirect to the status page: an inactive bridge's page says why
  (REQ-A.10); a project not effectively allowlisted gets REQ-D1.3's one-line notice with that reason.
- **REQ-D1.7 (Ubiquitous):** The refresh route shall be a `POST` under the area's CSRF control, and its `GET` shall
  redirect to the page and change nothing.
- **REQ-D1.8 (Event-driven):** When a page refresh is asked for, the bridge shall log it at info level with
  `project`, `vre_bridge.trigger = "page"`, `auth.subject` (the account id) and the result (started, lock held,
  not allowlisted, inactive; "too soon" goes with REQ-D1.5), and its `refresh ended` line shall carry the trigger.
- **REQ-D1.9 (Ubiquitous):** A refresh started from the page and its outcome shall be in the container's log and
  in the metrics, unlike the operator's refresh, whose output goes to `docker exec` only.

#### Replaced generations are kept for a grace period

Today a commit deletes every generation but the new one, its predecessor and those the replaced tokens named
(`GenerationWriter::commit`, `store/src/writer.rs`, the `keep` list before `delete_generations_except`), and
recovery deletes every generation neither token names as current or previous (`Subtrees::recover_one`,
`store/src/recovery.rs`). So two refreshes of one project within a reader's NFS attribute-cache interval can delete
a generation a reader still reads through a stale token: operations.md's "An accepted race". A refresh button makes
two refreshes in a row easy. The race is removed in `vre-bridge-store`, for every refresh path.

- **REQ-D1.10 (Ubiquitous):** `vre-bridge-store` shall delete a generation that no valid token names as current only
  once it has been replaced for longer than a grace period of one hour, whether the deletion is a commit's or
  recovery's. This replaces "keep the newest two". It applies to every refresh, the nightly run's, the page's and
  the operator's alike.
- **REQ-D1.11 (Ubiquitous):** A generation's replacement time shall be recorded by the bridge, on the bridge's host
  and with the bridge's clock, when the `sync` token that names its successor has been renamed into place: a
  per-project record in each subtree, written by `vre-bridge-store` by one rename, that maps each replaced generation
  to that instant. No reader writes it, no reader's clock is read, and no reader needs it; the token format does not
  change.
- **REQ-D1.12 (Unwanted-behaviour):** If a generation that no token names has no replacement time (the record was
  lost, or a killed refresh left a generation no token ever named), then `vre-bridge-store` shall record the current
  time as its replacement time and keep it for the grace period. A missing or unreadable record never lets a
  generation go earlier; at worst it goes one grace period late. When a token cannot be read, no generation is
  deleted, as today.
- **REQ-D1.13 (Event-driven):** When a refresh commits, and when recovery runs (at start and before each nightly
  run), `vre-bridge-store` shall delete the project's generations past the grace period, and drop their lines from
  the record.
- **REQ-D1.14 (Ubiquitous):** A Removal is unchanged: its tokens go in one nightly run and its directories in a
  later one, which is more than the grace period apart.

Disk cost: a burst of refreshes of one project keeps one generation per refresh in the last hour, plus the current
one, in both subtrees, all on the `bridge` dataset's 10 GiB quota. The page's storage bar (REQ-B.3) and the
free-space gauge (REQ-B.7) show it.

### D2. Runtime overrides (PR 3)

- **REQ-D2.1 (Optional):** Where the deployment sets `EDITOR_VRE_BRIDGE_OVERRIDES` (indicatively `on`; unset or
  anything else is off), the bridge shall have an **Overrides** page at `/vre-bridge/overrides`, in its header's
  navigation (`Overrides.dc.html`): the effective allowlist as a table (project, server, what the override changed:
  "added" or "was rdu-31", and a **Remove** button per row), and beneath it one form, project and server, with the
  button **Add or move**: a project not listed is added with that server, a listed one is moved to it. Remove and
  Add or move each lead to the confirmation (REQ-D2.10) before anything changes. Where the setting is not on, there
  is no Overrides entry and every override route answers 404.
- **REQ-D2.2 (Ubiquitous):** An override shall name a configured server. The bridge shall build a client, reading
  and probing its signing key, for every server that `EDITOR_VRE_BRIDGE_SERVERS`, `KEY_IDS` and
  `SIGNING_KEY_FILES` configure in full, not only for those the environment's allowlist names (a change to
  `parse_servers` in `core/src/settings.rs` and `servers()` in `bridge.rs`); a server configured only in part is
  not offered. Servers, keys, key files, paths, limits and every other setting cannot be overridden.
- **REQ-D2.3 (Ubiquitous):** The bridge shall hold overrides in memory only. The effective allowlist is the
  environment's with the overrides applied; the nightly run, its removal, the page refresh and the gauges read the
  effective allowlist; a nightly run reads it once when it begins.
- **REQ-D2.4 (Event-driven):** When the process restarts, the overrides shall be gone and the environment's
  allowlist in force again, with no step by anyone.
- **REQ-D2.5 (Unwanted-behaviour):** If an added project ships a file mapping and its server has no IIIF base, then
  the bridge shall refuse the override (`Settings::check_iiif_bases`'s rule). If a shortcode is not four upper-case
  hexadecimal digits, it shall refuse it.
- **REQ-D2.6 (Unwanted-behaviour):** If an override would leave the effective allowlist empty, then the bridge shall
  refuse it, because an empty allowlist removes nothing and the removal would silently not happen.
- **REQ-D2.7 (State-driven):** While the effective allowlist differs from the environment's, every bridge page but
  the override confirmation shall show a banner (`Overrides.dc.html`) saying that this process runs a different
  allowlist than its environment and that a restart reverts it, listing each difference ("added 0854 from rdu-31",
  "removed 0868", "083C: rdu-31 › stage", with "›", never "→"), and giving the full target value of
  `EDITOR_VRE_BRIDGE_ALLOWLIST` in a copyable block, naming the variable, ops-deploy's `deposit` stack and both
  host_vars files,
  `host_vars/deposit-stage-01.yml` and `host_vars/deposit-prod-01.yml` (the process cannot tell stage from prod:
  the image sets `EDITOR_ENV=PROD`), worded so it can be handed to an agent that opens the ops-deploy pull
  request.
- **REQ-D2.8 (Ubiquitous):** Each override change shall be a `POST` under the CSRF control, applied atomically as
  a delta (add, remove, set server) so two members' changes do not overwrite each other, logged with
  `auth.subject` and written to the history (REQ-C.2).
- **REQ-D2.9 (State-driven):** While the bridge is inactive, overrides shall be refused.
- **REQ-D2.10 (Ubiquitous):** Before an override is applied, a confirmation page (`ConfirmOverride.dc.html`: the
  question as its `h1`, "Move 0868 to rdu-31?", one sentence of effect, **Confirm** and **Cancel** back to the
  Overrides page) shall state its effect on public data in plain words, and the member shall confirm it. The
  sentence carries the points below that apply to the change, in short:
  - **Adding** a project puts it online in the Access Area at the next nightly run, or at once with a page refresh:
    its public data is written to `sync` and `media`, which `access-server` serves.
  - **Removing** a project takes it offline at the next nightly run: its Ready tokens are removed, `sync`'s first,
    and its data is deleted in a later run (Removal).
  - **Changing the server** makes the next nightly run refresh the project from the new server (a forced refresh,
    since the token names another server), replacing what is online with that server's data.
  - **A restart reverts every override, and the next nightly run reconciles**: a project added by override is
    removed, a project removed by override is refreshed back, a changed server is refreshed back from the
    environment's server. Stage follows `main` (`.github/workflows/editor-docker-publish.yml:47`), so every merge
    to `main` redeploys stage and reverts its overrides. The page says this as "a restart reverts it";
    `operations.md` carries the rest.
- **REQ-D2.11 (Ubiquitous):** The operator's refresh (`vre-bridge-refresh`, a second process) shall go on reading
  the environment only; operations.md shall say it does not see overrides.

### E. Security and observability (all PRs)

- **SR-1. No address in logs or history.** Bridge page events carry `auth.subject` (account id) and `auth.groups`
  in the form `editor_ports::Groups` displays, never an address, a cookie or a session token.
- **SR-2. State changes are `POST`.** Every route that changes state is `POST` under `csrf::require_same_origin`;
  its `GET` changes nothing. Tests assert both per route, as the editor's do.
- **SR-3. Refusals are pages.** A refusal by group is the 403 page in the shell (REQ-A.5); a malformed shortcode is
  the 404 page; a refused refresh redirects to the status page with a one-line notice (REQ-D1.3, REQ-D1.6); a refused
  override re-renders the Overrides page with the reason. No refusal is a page of its own.
- **SR-4. No secret on the page.** The page shows server ids and base URLs, never key ids' key material, key file
  paths, the signing key, a token or a value of a dump. The `Inactive` reason is shown verbatim; its text already
  never holds a key (`bridge.rs`, `SettingsError`).
- **SR-5. Values only from fixed sets.** Shortcodes on the page and in routes come from the effective allowlist or
  a subtree's shortcode directories; a route segment that is not a shortcode is a 404 before any file access.
- **SR-6. Panics.** Every task the page spawns is wrapped in `withhold` (`areas/deposit/vre-bridge/CLAUDE.md`).
- **REQ-E.1 (Ubiquitous):** New attributes on metrics come from fixed sets or the allowlist (`project`,
  `location`, `trigger`), never from data.

### If the history is postponed

Group C is one migration, one store module and one `Report` implementation; nothing in A, B or D needs it. Without
it: REQ-B.1's last outcome comes from the in-memory state the gauges read (since the last start); REQ-C.8 and
REQ-C.9 do not apply; REQ-D1.8 and REQ-D2.8's log lines stay, so "who triggered what" is in the container's log for
its retention; the bridge has no History page and the status page no recent entries.

## Decisions to record

- **Split `areas/deposit/ADR-0006`.** It keeps its number and its file and becomes *DaSCH members sign in to the
  editor with Google*: the method, the two domain gates, matching by verified address, the library, edu-ID as
  successor. The group clauses move out.
- **New `areas/deposit/ADR-0007`, *Access is group membership*.** Groups say who people are: `depositor`, `staff`,
  `rdu`, any combination; `rdu` counts as `staff` by the one rule in `Groups::has`; rights are asked per group,
  through one function per capability. It records Staff's first right, the VRE bridge page, whole, actions
  included. Under Considered Options, *deferred*: roles beside groups (groups say who people are, roles what they
  may do), which come back when a capability needs a right not every member of a group should hold. The existing
  rejected options about one role per account and a stored `staff` row for RDU move here. `Enforced by:` moves
  with them (`test_groups_has_rdu_always_counts_as_staff`, the `user_groups` schema tests, the Staff route tests,
  the bridge's route test). Citations of the groups clauses move from 0006 to 0007 in the same commit:
  `ARCH-MAP.md` (identity section), `docs/src/editor/authentication.md` (Authorization),
  `docs/src/editor/architecture.md`, `areas/deposit/identity/CONTEXT.md`, `docs/src/repo_structure.md`, and a row
  in `docs/src/decisions.md`; each is checked for which half it cites.
- **Rewrite `areas/deposit/ADR-0005` in place.** Its clause "The bridge has no routes and no `web` crate" becomes
  the shape above (views in `vre-bridge-web`, routes in `vre-bridge-server` behind the facade, its own `ports`
  crate for who is asking). "The Ready tokens are the bridge's only state about projects; beside them it keeps its
  lock file and the date of its last nightly run" gains the history file. "An operator refreshes one project on
  demand with a `deposit-server` subcommand" gains the page refresh. "The allowlist and the servers are
  `deposit-server`'s environment" gains: the environment is the source of truth; a deployment may enable
  in-memory overrides of the allowlist and a project's server, lost at restart. "The previous generation stays until
  the project's next successful refresh … older ones are deleted" becomes: a replaced generation stays for a grace
  period after its replacement, recorded by the bridge (REQ-D1.10 to REQ-D1.13). Considered Options gains: a
  persistent override store (rejected: two sources of truth for what is public), Grafana as the page's source
  (rejected: the page would depend on a second system and its retention), a minimum interval between refreshes of
  one project (rejected: it narrows the race; the grace period removes it).
- **Root ADR-0003** needs no change: the routes are in the entry crate.
- **`areas/deposit/ADR-0004`'s shell bullet** gains the bridge: `deposit-shell` renders each product's header (the
  editor's and the bridge's) and footer, still one copy for the area, and names `/vre-bridge` and the bridge's
  cross-link as string literals like its other routes.

## Documentation

The stack updates, each in the PR that changes the behaviour:

- `docs/src/vre-bridge/operations.md`: "It has no routes" goes; a section on the page, the page refresh (in the
  container's log, unlike the operator's), the overrides and `EDITOR_VRE_BRIDGE_OVERRIDES`, the history file and
  its retention (30 days), the operator's refresh writing to it; the free-space gauge in Metrics and an alert on
  it. *Layout*: "keeps the new generation and the previous one" becomes the grace period and its record. *What to
  know*: the "An accepted race" bullet goes, and the stale "stage and prod both dump from prod" (line 302) is
  corrected: stage dumps from `stage` and `rdu-31`, prod from `prod` (ops-deploy `origin/main`), and both run at
  06:00 UTC, so the busy-slot advice is rewritten for that.
- `areas/deposit/vre-bridge/CONTEXT.md`:
  - **Shipped inputs**: "An allowlisted project needs its directory, empty if it ships nothing: without one it is
    refused" is wrong. A project without its directory ships nothing (the empty sequence's digest); only an inputs
    root that is missing or not a directory fails the project, with reason `inputs`.
  - **Refusal**: drop "no Shipped inputs directory", for the same reason.
  - New terms: **Page refresh**, **Override**, **Effective allowlist**, **History**. Identity's groups are called
    **account group** here, never "group" alone, which in this capability's vocabulary is DSP-API's permission
    group (`knora-admin:UnknownUser`, the **Public** entry).
- `areas/deposit/vre-bridge/CLAUDE.md`: seven crates; the page's crates and their bans; the rule that every page
  refresh goes through `refresh_guarded`; the effective allowlist; the grace period and its record (also
  **Generation** in `CONTEXT.md`).
- `areas/deposit/identity/CONTEXT.md` (**Staff**: no longer "grants nothing"), `areas/deposit/identity/CLAUDE.md`
  (the new adapters), `areas/deposit/editor/CLAUDE.md` and `docs/src/editor/authentication.md` (Authorization: the
  Staff row grants the bridge page; `/` redirects a Staff-only account there; the staff page is gone; Staff's
  `Home`), `docs/src/editor/routing.md` (the root's answers), `areas/deposit/server/CLAUDE.md` (a third router).
- The VRE bridge PRD's REQ-3.4 ("keep a project's previous generation … until the next successful refresh") is
  superseded by REQ-D1.10; specs are not rewritten (`docs/specs/CLAUDE.md`), so the ADR and the docs carry it.
- `ARCH-MAP.md`: the bridge's section (new crates, edges, durable state), identity's (`identity-store` on
  `vre-bridge-ports`), `deposit-server`'s, the shell's (the bridge's header and footer, the cross-links,
  `STAFF_ONLY`), through `/dune:dune-map`.
- `.github/scripts/check-capability-deps.sh` and the `check-views-no-axum.sh` scope for the new `web` and `ports`
  crates.

## Acceptance criteria

Automated unless marked otherwise.

1. A Staff-only, an RDU and a depositor-in-`staff` session each get `/vre-bridge` with status 200 in the bridge's
   header (**DaSCH VRE Bridge**, Status and History, the account's name, Sign out) and not the editor's; the RDU and
   depositor-in-`staff` pages carry the quiet **Metadata Editor** link, the Staff-only page does not. A
   depositor-only session gets 403 with `STAFF_ONLY` in the bridge's header, with the **Metadata Editor** link and
   no navigation; no session is redirected to `/login?next=/vre-bridge`. Every editor and identity page shows the
   quiet **VRE Bridge** link to an account in `staff` and to no other, and its menu entries are unchanged.
2. The bridge's route test fails for a route with no stated expectation; every `POST` route refuses a cross-site
   request (CSRF) and its `GET` changes nothing.
3. The capability functions answer from groups alone, pinned by a table test over every combination of groups.
4. `/` answers a Staff-only session with 303 to `/vre-bridge`, RDU and depositor sessions (a depositor in `staff`
   included) with 303 to `/projects`, and no session with 303 to `/login`; the staff page is gone. The 403 page for
   a Staff-only session links `/vre-bridge`; a 404 rendered with no viewer still links `/`; `NOT_FOR_STAFF` no longer says there is nothing for a DaSCH
   member; the editor's and identity's Staff tests pass. With the bridge inactive, the redirect lands on a 200 page
   naming the reason and linking the history.
5. Over a fixture with one project online, one offline, one whose last refresh failed and one shortcode directory
   not allowlisted, the status page shows the six columns of REQ-B.1 for the three allowlisted projects, the failure
   as one line, nothing for the directory, one storage bar and the latest five history entries, and renders without
   taking the lock (a test holds the lock while rendering).
6. An unreadable token and an unreadable location each show as unreadable while the rest renders.
7. The free-space gauge reports one point per location; operations.md's Metrics table lists it.
8. Each event of REQ-C.2 appends one entry with its trigger and, for a member's action, the account id; no entry
   and no log line in these paths holds an address (capturing subscriber).
9. Entries older than 30 days are gone after a nightly run; a page refresh with no end is closed as interrupted
   at start; `last_check` after a restart comes from the history; an operator's refresh appends an entry with
   trigger `operator` and no account id.
10. With the history file unwritable, refreshes go on, the page says the history is unavailable, and
    `deposit-server` serves.
11. A page refresh with the lock free runs once, forced, and the status page shows it running, with no Refresh
    button, until it ends; with the lock held it starts nothing and redirects to the status page with the one-line
    notice; a busy dump slot ends it at once as `Failed(Busy)`.
11a. With a fake clock in `vre-bridge-store`: three refreshes of one project within an hour leave every replaced
    generation in place; a commit or a recovery after the grace period deletes those past it and keeps the current
    one; a generation with no recorded replacement time gets one and survives the next commit; an unreadable token
    deletes nothing; the replacement time is taken after the `sync` token's rename.
12. A page refresh's `refresh ended` line carries `vre_bridge.trigger = "page"` and its counter increments.
13. With `EDITOR_VRE_BRIDGE_OVERRIDES` unset, the override routes answer 404 and the header has no **Overrides**
    entry.
14. With it set: adding, removing and changing a server each change the effective allowlist the next nightly run
    reads (fake `Vre`, gated `FakeClock`); a fully configured server the environment's allowlist does not use is
    selectable; an unknown or partly configured server, a bad shortcode, a DaTEI project without an IIIF base and a
    change that empties the allowlist are refused; **Add or move** on a listed project moves it; the banner lists
    each difference with "›", the full target `EDITOR_VRE_BRIDGE_ALLOWLIST` and both host_vars files, on the
    Status, History and Overrides pages and not on the confirmation.
15. A bridge built again from the same settings (the restart) has no overrides.
16. The confirmation of each override states its public effect and the restart revert (rendering test).
17. **Manual, on stage after each PR's deploy:** a DaSCH member signs in with Google and sees the page; on PR 2,
    refreshes 0803 and sees it running and then refreshed; on PR 3, adds and removes an override and copies the
    banner's value.

## Risks

- **Replaced generations cost disk for an hour.** A burst of refreshes keeps one generation per refresh in both
  subtrees until the grace period passes, on the `bridge` dataset's 10 GiB quota. The storage bar and the gauge
  show it before a member presses the button again.
- **Overrides on stage are short-lived.** Stage follows `main` (`.github/workflows/editor-docker-publish.yml:47`),
  so every merge redeploys stage, restarts the process and reverts the overrides; the next nightly run then
  reconciles, taking an added project offline again. The banner and REQ-D2.10's wording are the guard; the
  ops-deploy pull request is the lasting path.
- **A refresh in the server process shares its memory.** As the nightly run already does: one lift at a time under
  the lock, sized by `MAX_UNPACKED_BYTES` (operations.md, *The caps bound memory as well as disk*).
- **A deploy during a page refresh kills it.** Stop-first deploys end the process; recovery at start handles the
  subtrees, REQ-C.8 the history.
- **Free space for `sync` and `media` is the `bridge` dataset's quota as `statvfs` sees it through virtiofs.**
  Assumed, not verified on the hosts.

## Delivery and human actions

- **Three stacked dsp-repository PRs**, in order: PR 1 (A, B, C, E), PR 2 (D1, the grace period included),
  PR 3 (D2). Group C may move to a fourth PR on top (*If the history is postponed*).
- **An ops-deploy PR, delivered with this work**, enables overrides on stage: `EDITOR_VRE_BRIDGE_OVERRIDES` in
  `host_vars/deposit-stage-01.yml`, and its wiring in `deposit.yml`'s `deposit_vre_bridge_env`. It is merged only
  after a `deposit-server` release containing PR 3 has reached stage; before that the variable is ignored, so an
  earlier merge would be harmless but would read as if overrides existed. Prod stays without it.
- **Owner, after each deploy:** acceptance criterion 17 on stage.

## Decided

Settled by the owner on 2026-12-15, after the first draft:

1. Routes and extractor in `vre-bridge-server` behind `VreBridge::router`, views in `vre-bridge-web`; ADR-0003
   unchanged.
2. History at `<EDITOR_DB_DIR>/vre-bridge.sqlite`, passed in by `deposit-server`; no history when it is unset.
3. Retention 30 days, pruned at each nightly run, because entries carry account ids.
4. The operator's refresh writes the history, trigger `operator`, no account id.
5. No minimum interval between refreshes; replaced generations are kept for one hour after their replacement,
   for every refresh path (REQ-D1.10 to REQ-D1.14).
6. Clients for every fully configured server; an override may pick any of them.
7. An override that would remove the last allowlisted project is refused.
8. No review-queue count on bridge pages. (Moot since 11: the bridge's header has no editor menu.)
9. The banner names the variable, the `deposit` stack and both host_vars files.
10. The bridge page is the home of a Staff-only account: `/` redirects there, the staff page goes, Staff's `Home`
    points there, and an inactive bridge's page says why.

Settled by the owner on 2026-12-15, with the approved design (*Design*):

11. The bridge is its own product: its own header (**DaSCH VRE Bridge**, logo, Status, History, Overrides when on,
    the account's name, Sign out) and a minimal footer, never under the editor's header or menu; same
    `deposit-server`, same host, `/vre-bridge`, same sign-in.
12. Cross-links: the editor's header shows a quiet **VRE Bridge** link, set apart from its menu, to every account in
    `staff`; the bridge's header shows a quiet **Metadata Editor** link to an account that also has editor access.
    A Staff-only account's `/` still redirects to `/vre-bridge`.
13. The pages carry only what the design shows: the status page is a summary line with one storage bar, a
    six-column projects table, failures as one line, and the last five history entries; the history page has four
    columns, a compact filter and one pager link. What the bridge computes and the page no longer shows stays only
    where something else needs it (gauges, history entries, logs).
14. A refused refresh redirects to the status page with a one-line notice; no dead-end page.
15. Overrides have their own page, `/vre-bridge/overrides`; "Add or move" adds a project or moves a listed one;
    removing goes through the confirmation.
16. The confirmation shows no drift banner; every other bridge page does.
17. Page titles and `h1`s are **Status**, **History**, **Overrides**; the banner writes a server change with "›".

## Appendix: notes for the plan

Mechanism detail, not requirements:

- The effective allowlist replaces reads of `settings.allowlist` in `Active::shortcodes`, `Active::entry`,
  `nightly.rs` (`prepare`, `refresh_all`) and the start-time work; an `ArcSwap` or a `Mutex<Allowlist>` beside
  `Arc<Settings>`. `Refresher` takes the entry it is given, so a server override reaches `decide` unchanged.
- `RefreshReport` needs a trigger; the history is a second `Report` composed with `OtelReport`.
- `statvfs` is not in `std`; `rustix` or `nix` are the candidates, checked for Bazel builds.
- `vre-bridge-store` is synchronous `std::fs` today; the history's driver (the editor's and identity's stores use
  `sqlx`) changes that rule for one module, which `areas/deposit/vre-bridge/CLAUDE.md` then states.
- The page's "what runs now" is in-process state set by the nightly run and the page refresh; a running operator's
  refresh is invisible until its history entry.
- `build_app` takes a third router; its tests (`router.rs`) and `cross_capability::header_menu` cover the
  cross-links' hrefs. `shell::root` in `editor-web` answers a Staff-only account with the redirect; Staff's `Home`
  becomes the bridge page in place of `Home::START`.
- The replacement record: a dotfile per project in each subtree (e.g. `<subtree>/<shortcode>/.replaced`), lines of
  `<generation> <RFC 3339 instant>`, rewritten by temp file and rename. `shared-stand-in`'s layout and the readers
  are checked to ignore it, as they ignore `.ready.*.tmp`. `GenerationWriter::commit` and `recover_one` take a
  clock argument so tests can move time.
