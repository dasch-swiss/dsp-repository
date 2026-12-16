---
plan: docs/specs/2026-12-15-vre-bridge-admin-page/02-feat-vre-bridge-admin-page-plan.md
target_repo: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/bridge-dashboard
base_commit: dbf8ce16
branch: feature/dev-8575-vre-bridge-page
started: 2026-12-15
problem: >
  Seeing or steering the VRE bridge needs server or Grafana access: its state is in gauges and log lines, a
  refresh on demand is `docker exec … vre-bridge-refresh`, and the allowlist is an ops-deploy pull request.
  Nothing records what happened beyond log retention, and nothing watches the `bridge` dataset's 10 GiB quota.
  Since #701 every DaSCH member can sign in with Google into the `staff` group, which grants nothing yet. The
  plan gives Staff its first right: a `/vre-bridge` admin page in `deposit-server` with status, free space,
  a 30-day history, a refresh on demand and, where enabled, allowlist overrides for the running process.
symptoms:
status: in-progress
autonomy: decide
---

# Execution Journal: 02-feat-vre-bridge-admin-page-plan

## Repos

| repo | base_commit | branch | merge_strategy | status | pr |
|------|-------------|--------|----------------|--------|----|
| dsp-repository | dbf8ce16 | feature/dev-8575-vre-bridge-page | rebase | in-progress | — |
| ops-deploy | — | (created in Phase O) | rebase | in-progress | — |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|-------------------|
| 1 | reviewed | dsp-repository@e28f0c1b | 2 |
| 2 | reviewed | dsp-repository@3b4858a2 | 1 |
| 3 | reviewed | dsp-repository@10323131 | 2 |
| 4 | reviewed | dsp-repository@886f4077 | 2 |
| 5 | reviewed | dsp-repository@59c38455 | 2 |
| 6 | reviewed | dsp-repository@59395c2a | 2 |
| 7 | reviewed | dsp-repository@76d0fd9d | 2 |
| 8 | reviewed | dsp-repository@1378f72f | 2 |
| 9 | reviewed | dsp-repository@9dd655f0 | 2 |

## Archived phases

- Phase 1: 3 chunks, ids 1.1 to 1-review-2, highest number 1.1, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md
- Phase 2: 4 chunks, ids 2.1 to 2-review-1, highest number 2.3, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md
- Phase 3: 5 chunks, ids 3.1 to 3.R2, highest number 3.3, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md
- Phase 4: 9 chunks, ids 4.1 to 4.R2, highest number 4.6, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md
- Phase 5: 7 chunks, ids 5.1 to 5.R2, highest number 5.5, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md
- Phase 6: 8 chunks, ids 6.1 to 6.R2, highest number 6.6, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md
- Phase 7: 7 chunks, ids 7.1 to 7.7, highest number 7.7, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md
- Phase 8: 6 chunks, ids 8.1 to 8.R2, highest number 8.4, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md
- Phase 9: 6 chunks, ids 9.1 to 9.R2, highest number 9.4, in 02-feat-vre-bridge-admin-page-plan-journal-archive.md

## Chunk queue

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|

## Deferrals

- Phase 3: scope (Warning): no test ties the bridge header's `has_editor_access` (depositor or rdu) to the editor's `Authenticated`, nor the editor's `bridge_link` (`groups.has(Staff)`) to `may_see_bridge`; a group change on one side alone fails nothing (dune review). A test in `deposit-server` over every group combination, named in ADR-0007's `Enforced by:`, needs `deposit-server`'s tests to name `vre-bridge-ports`, a new edge the plan does not name.
- Phase 8: scope (Warning): a replacement record that can never be written (a directory at `.replaced`/`.replaced.tmp`, a full or read-only file system) now only logs a warning at each commit and recovery; generations without a line are then never stamped and older ones keep their lines, so nothing visible says the record is stuck (security review). A metric or gauge for it is a new instrument the plan does not name.
- Phase 6: scope (Warning): no metric for the history: a `vre_bridge.history.dropped` counter (by `write`) and a `vre_bridge.history.available` gauge would make a dropped row or an unavailable file alertable; today each is a log line (observability review). New instruments the plan does not name.

## Deviations

- Phase 2: provisional: ARCH-MAP.md was edited by hand following `/dune:dune-map`'s format, without its `AskUserQuestion` overwrite confirmation (the executor cannot reach the user) and without new fingerprints (see side finding). Alternatives set aside: leave the checkbox open and block the phase; run a full `update` with Explore re-verification of both components. Why: the edit is a targeted entry change a revert undoes, and the plan names exactly these entries. Commit 025bb413, now 96a0ef60.

- Phase 2: provisional: `vre-bridge-ports`' visibility omits `//areas/deposit/vre-bridge/web` for now, against the plan's *Technical Considerations* visibility list; the grant moves to Phase 3 (deferral above). Alternatives: keep the grant to a not-yet-existing package (Bazel accepts it). Why: three reviewers (dune, reference, consistency) found the map and CLAUDE.md naming a consumer that does not exist and ADR-0004 saying there is none; the end state after Phase 3 is the plan's. Commit 96a0ef60.

- Phase 3: provisional: `deposit-server`'s `BUILD.bazel` does not add `vre-bridge-ports` (plan item "`BUILD.bazel` adds `vre-bridge-ports`"): the root names no ports type, `Arc<LiveBridgeAuthenticator>` coerces to the port's trait through the transitive crate, and the file's comment says the binary links no `ports` crate. Alternatives: add the dep unused. Why: least scope, no unused edge. Its test target takes `vre_bridge_server_test_support` instead, over the ports' test build. Commit 21033546.

- Phase 3: provisional: `BridgeWeb` gains `traceparent: fn() -> Option<String>`, which `deposit-server` fills with its `extract_traceparent`, beside the plan's `authenticator`, `directory`, `css_href`. Alternatives: a third copy of `traceparent.rs` in `vre-bridge-server` (new deps `tracing-opentelemetry`, `shared-telemetry` and a visibility grant), or no `<meta name="traceparent">` on bridge pages. Why: one copy, no new dependency. Commit 21033546.

- Phase 3: provisional: ARCH-MAP.md edited by hand in `/dune:dune-map`'s format, as in Phase 2 (no `AskUserQuestion` confirmation, no fingerprints). Alternatives: block the checkbox. Why: targeted entry edits a revert undoes. Commit 21033546.

- Phase 3: provisional: root ADR-0003's examples now say a capability whose host runs work beside its routes takes `server` as its entry crate with views in a `web` crate beside it, and the extractor rule reads "the crate that holds its handlers" (`web`, or `server` where `web` holds views only). Alternatives: leave the extractor sentence naming the web crate and only fix the examples. Why: the plan asks that the rule reads as kept; the decision (roles, one modulith) is unchanged. Commit 21033546.

- Phase 3: proposed: the inactive page shows the `Inactive` reason verbatim to every `staff` account (decided: inactive page 200 with the reason, plan "reason verbatim"); security review: a configuration error names server file-system paths (output locations, work dir, lock file, key files) and `io::Error` text, shown to any `@dasch.swiss` Google sign-in. Proposed: show the variable name and a fixed phrase on the page, the paths and inner errors in the log only (or the full reason only to `may_override`). Not changed.

- Phase 3: proposed: the next run's local time is in a `title` on a `span` only (approved design: UTC with local time on hover); accessibility and principles reviews: invisible on touch and to keyboard and most screen-reader users. Proposed: show it inline, e.g. `Next run 2026-12-16 06:00 UTC (07:00 Europe/Zurich)`, or in `<time>`. Not changed.

- Phase 4: provisional (the session's correction, after Phase 3): the inactive page shows only the variable and the fixed cause "is not valid; the log names the cause" for a configuration error (decided O6: "renders 200 with the reason"; plan P29: "the reason verbatim"); the full reason stays in the log. Alternatives: the verbatim reason (Phase 3), the full reason only to `may_override`. Why: the reason names server paths and io errors and `staff` is any `@dasch.swiss` sign-in. Commit 28742b1f (a `fixup!` of Phase 3's commit).

- Phase 4: provisional: the next run's local time and each project's exact last-update time are also in an `sr-only` span inside their element (decided design: shown in `title` only; the Phase 3 proposal to show the local time visibly is still open). Alternatives: leave title-only; `aria-label` on `<time>` (prohibited on its generic role). Why: screen-reader users reach the time with no visible change; touch and keyboard users still do not (the open proposal covers them). Commit 698fbc44.
- Phase 4: provisional: the pending-removal line ("<SC> is no longer allowlisted; its data is being removed.", one per shortcode directory the allowlist does not name) is on the status page as the session's correction (O11) directs; this makes the PRD's REQ-B.2/AC 5 ("nothing for the directory") and plan P25 untrue, which the plan's Phase 4 and P25 wording now say. Commits 96929e39 (`pending_removal`), 87179f0a (the line).
- Phase 5: provisional: ARCH-MAP.md's VRE bridge entry edited by hand in `/dune:dune-map`'s format (no `AskUserQuestion` confirmation, no fingerprints), as in Phases 2 and 3; it also now lists the instruments that exist (`vre_bridge.refresh.duration`/`.size` were named but are not made). Alternatives: leave the map stale. Why: targeted entry edits a revert undoes. Commit 72eb5b80 (a `fixup!` of 3496f484).
- Phase 6: provisional: ARCH-MAP.md edited by hand in `/dune:dune-map`'s format, as in Phases 2 and 3 (no `AskUserQuestion` confirmation, no fingerprints): the bridge's durable state gains `vre-bridge.sqlite`. Alternatives: block the checkbox. Why: a targeted entry edit a revert undoes. Commit 66abb0a9, now 3a67d651.
- Phase 6: proposed (dune review DUNE-002): rows are pruned only at a nightly run's start (decided O3), so a bridge that runs no nightly run (inactive, `prepare` stopping early, the lock held for days) keeps rows with account ids past 30 days. Proposed: prune also in `start()`'s sweep. Not changed.
- Phase 6: proposed (principles, rust and security reviews): `close_interrupted(built_at)` runs before the lock attempt (plan P3), so a second live `deposit-server` (a rolling deploy) would close the first's open page and nightly rows as `interrupted`. Refreshes are unaffected. Proposed: sweep only once the lock is taken, or note the single-server assumption. Not changed.

- Phase 7: provisional: an override's `detail` forms are fixed as `add <SC>=<server>`, `remove <SC>`, `server <SC>=<from>><to>` (plan names only `add 0803=stage`), read by `shown_history::change`; Phase 12 must write these. Alternatives: leave overrides unreadable until Phase 12 (the vocabulary test would then not cover `override`). Why: P28 names the three phrases and the test covers every kind. Also: a closed `interrupted` row whose reason is not `restart` (a nightly run that returned early or panicked) reads "… interrupted" without "by a restart", a phrase the design does not show. Commit 97a7e14f (now ca5f24fd; the grammar moved to store's `OverrideDetail` in review).

- Phase 7: provisional: a malformed `page` (not a whole number from 1, or too large) answers the bridge's 404 like a malformed `project` (plan P8 names only `project`). Alternatives: ignore it and show page 1; axum's 400. Why: one refusal for a bad query value, no guessing. ARCH-MAP's shared-names and bridge entries edited by hand in `/dune:dune-map`'s format, as in earlier phases. Commit 90d7d310 (now b945eb10).

- Phase 7: provisional: `areas/deposit/ADR-0005`'s sentence "the one fact it hands back is each project's last check" now names the last outcome too, which plan P5 makes true; the decision (history is never the source of what is online) is unchanged. Alternatives: leave the ADR sentence untrue. Commit 9a5d1dff (now b1827c5e).

- Phase 8: proposed (security review): no cap on how many replaced generations a project keeps within the hour (decided O4: no minimum interval; a generation goes only once replaced for longer than an hour). A burst of page refreshes of a large project multiplies its size on the dataset's quota, and a full quota fails every project's refresh. Proposed: keep the hour but count retained generations in a free-space check before a refresh, or refuse a page refresh while N replaced generations of that project are within their hour; a newest-N cap would delete within the hour and reopen the race. Not changed; operations.md *What to know* names the disk cost.
- Phase 8: provisional: a token's `previous_generation` no longer keeps a generation by name in commit or recovery; it is kept only by its line (PRD REQ-D1.10 "no valid token names as current … replaces keep the newest two"); this applies to a `Broken::MissingGeneration` token too, whose predecessor now goes an hour after its replacement where it used to stay. Also: a commit whose replaced `sync` or `media` token cannot be read records and deletes nothing (it used to delete, ignoring the unreadable token), matching the plan's test "an unreadable `sync` or `media` token deletes nothing". And a record write failure is logged, not an error, and expired generations are deleted before the record is rewritten (rust review: recovery used to fail every refresh of the project on a record it could not write). Alternatives: keep previous by name (the grace period would then never shorten retention); fail recovery on a record write error. Commit 12d41312, now 09e957d2.
- Phase 8: provisional: ARCH-MAP.md's `vre-bridge-store` bullet edited by hand (the replacement record), as in earlier phases; the plan's Phase 8 names no ARCH-MAP change. Commit 2400edfa, now dd584059.
- Phase 9: provisional: ARCH-MAP.md's `vre-bridge-server` entry (routes, page refresh, `refresh`'s `Option<EventKey>`) was edited by hand in `/dune:dune-map`'s format, as in Phase 2, after the dune and consistency reviews found it stale; no fingerprints refreshed. Alternatives set aside: leave it stale; run `/dune:dune-map update` (needs the user's overwrite confirmation). Commit 475bc07e.

## Side findings

- Phase 1: review fix commits are amended into the phase commit (brief: one commit per phase), so 1.1 SHA b4be7461 no longer resolves on the branch; fda16f99, then 65bbbf71, replaces it.
- Phase 1: not acted on (Suggestions): a note in ADR-0007 that its "who joins staff" bullet changes if ADR-0006 is retired; neither ADR names a test for the Staff-only code refusal (true before the split too).
- Phase 2: one commit for the phase (brief: one commit per phase), so 2.1–2.3 share 025bb413; review fixes are amended into it.
- Phase 2: ARCH-MAP fingerprints not rewritten: `areas/deposit/identity` was already stale at 3b4858a2 (recorded a993b42cab52, index dbb203065fb0) and `areas/deposit/vre-bridge` has no Fingerprint line at all; refreshing them means re-verifying both whole entries (`/dune:dune-map update`), outside this phase.
- Phase 2: not acted on (Suggestions/scope): fail-closed tests over a fault-injecting store for `LiveBridgeAuthenticator`/`LiveBridgeDirectory` (`FaultyStore` has no `list` fault; `session::current`'s store-error path is identity-core's); `LiveBridgeDirectory` lists every user per call (as `LiveUserDirectory` does), a `find_by_ids` query would bound it; a static check that bridge call sites never test `groups.has` directly (worth adding once `vre-bridge-web`/handlers exist); simplicity's trims of the twin (`From<Group>`, both fake builders, `FakeFailure`) kept for parity with `editor-ports`; the session-rule tests in `live_bridge.rs` kept because the plan lists them.
- Phase 2: re-review after round 1 clean (dune approve, simplicity no defects); consistency noted "`vre-bridge-server` links the other four" (bridge CLAUDE.md, ARCH-MAP, `server/BUILD.bazel`) — still true, the server does not link `vre-bridge-ports` yet; Phase 3, which adds that dep and makes it seven crates, must update those three counts.

- Phase 3: not acted on: an `Inactive::Invalid` reason about a signing key file names the key file's path, and the inactive page shows the reason verbatim (plan accepts the reason verbatim; the key's bytes never appear, pinned by a test). `mosaic_tiles` grants `vre-bridge-web`, which uses no tile yet (later phases' table and bars).
- Phase 3: one commit for the phase; chunk 3.2 (docs) amended into 3.1's, a5bfc1f0 → 21033546.

- Phase 3 review, not acted on (Suggestions or plan-named): `mosaic_tiles` and `vre-bridge-ports` grant `vre-bridge-web`, which uses neither yet (plan items name both grants; later phases use them); `BridgeWeb::directory` is unread until a page shows names (plan names the field); the `Staff` extractor's non-`GET` branch is unreachable until a `POST` route exists (plan names it); the sign-in `next` drops the query (no bridge page has one yet; later phases with filters should keep `path_and_query`); logo `alt="DaSCH logo"` beside the brand text (kept consistent with the editor header); no sr-only "Signed in as" in the bridge header (the design shows the bare name and a test pins it); quiet links ~20 px high, footer legal links open new tabs unannounced; contrast pairs and focus ring for the browser check; simplicity's test trims (duplicate bridge-link and status-markup tests across crates, the constant-echo `Home::BRIDGE` asserts, the longest-match nav logic ahead of a second nav entry, `NextRun` owning its strings, inlining `serve::bridge_router`); a cross-site `POST /vre-bridge` refusal test belongs with the first bridge `POST`; ARCH-MAP's `vre-bridge-web` Tailwind `@source` boundary bullet and `footer.rs` in the shell's kit.

- Phase 3: round 2's fix (two doc sentences) was checked inline against ADR-0007 and the code, not re-reviewed by subagents; the fix-round cap is reached.

- Phase 4: review fix commits are `fixup!` commits of this phase's (and Phase 3's) commits, left for autosquash before the push; the branch carries them as working commits.
- Phase 4 review, not acted on (plan-named): the Actions column stays empty and the running line says "Refresh is available again when it ends" with no Refresh button yet (plan Phase 4 and Technical Considerations name both; Phase 9 adds the button); the duplicate "Projects" region names follow the design.
- Phase 4 review, not acted on (Suggestions): `IIIF_BASES`/`SERVERS` in `bridge.rs` duplicate core's constants, as the other variable names there already do (export them from core in one sweep); `ProjectLedger::each` holds the mutex during the OTel callback (copy first if `observe` grows); `Inactive::shown` could return `Cow<'static, str>`; `server.is_none()` as the removal test in `ProjectLedger::refresh`; Activity is process-local (an operator's refresh in another process is not shown, as the module doc says); a test that the lock is free at the moment the activity reads idle; `table_row_head_cell` in Mosaic for the hand-written row header; per-request cost and a token size cap for `token_status`; title plus sr-only may be announced twice by some screen readers (browser check).
- Phase 4: the running-line test blocks inside a `Plays::Checks` closure on std channels (bounded by 10 s timeouts) instead of the gated `FakeClock` the crate's CLAUDE.md describes for the nightly run's tests.
- Phase 4 re-review, not acted on (Suggestions, cap reached): `|_| report` in `with_parts` could say the test's report ignores the ledger; `NightlyHeld` could name where `lock` must not be cloned, or a test could catch an early release; `pending_removal` lists via `project_dirs` (tolerates an unreadable root) while `remove_unlisted` lists via `list_project_dirs` with `?` — they share the selection, not the listing; the plan's History wording "Refresh failed: …" has no code until the History page re-adds it (`LastRefresh::phrase` was dropped as unused); `unlisted` is not in ARCH-MAP's store symbol list.

- Phase 5: `free_space` reads `st_dev` through std's `MetadataExt::dev`, not `rustix::fs::stat` as plan P4 names; same value, no extra API. `stat` and `statvfs` are two calls, so a remount between them could make one file system read as two (rust review; cosmetic: the page then shows the fuller one); `open` plus `fstat`/`fstatvfs` would pair them.
- Phase 5: the storage bar's text is `binary_bytes` ("3.80 GiB of 10.0 GiB used"), three significant digits like the Size column, where the design shows "3.8 GiB of 10 GiB".
- Phase 5 review, not acted on (owner-approved design, P26 and the Accessibility table): the warning tint is colour only, the visible text does not change (a11y: WCAG 1.4.1; a "low space" word would change the design); the `role="img"` name repeats the visible text, so it is announced twice (a11y, maud); `role="meter"` would be more exact than `img`. For the browser check: contrast of both fills on the track, the bar at 320 px.
- Phase 5 review, not acted on (Suggestions): the page keeps sampling on render (plan P4) rather than reading the sampler's last value (principles, security: two statvfs per page view; a hung NFS mount would hold blocking threads); the log names the path through `StoreError`'s text (security: operator-set, logs already carry paths); a `vre_bridge.location.last_sample` gauge to see a stalled sampler (observability); the store test's `used()` and `device == dev()` lines mirror the code (simplicity); the sampler test polls a spawned task where one `sample_spaces` call would do; `Storage::Unreadable` for a zero-size file system; the unreadable text unstyled.
- Phase 5 re-review, not acted on (Suggestions, cap reached): an `Active::path(Location)` helper in `sample_spaces`; `Location::STORAGE_BAR` for the page's literal pair; a panicked page sample leaves the previous sample shown (was "Storage unreadable" before the paths merged); ARCH-MAP fingerprints still not recomputed (`/dune:dune-map update`); a test pinning the alert's 20 % to `LOW_FREE_PERCENT`. Review fix commits are `fixup!`s for the finalizer's autosquash.
- Phase 6: chunk SHAs after the review round's autosquash: 6.1 6ad8bad2 → af4d07a1, 6.2 7c509ceb → 143bbd37, 6.3 63fb0a07 → b8dad680, 6.4 92ff8d39 → e8778adf, 6.5 ebcd1665 → 63cedf90, 6.6 66abb0a9 → 44ffa741. After round 2: 6.1 → a50738fb, 6.2 → ee35e127, 6.3 → 6b4e2ae2, 6.4 → 3ef46336, 6.5 → 8a356a0c, 6.6 → 3a67d651 (final).
- Phase 6 re-review, not acted on (Suggestions, cap reached): ARCH-MAP bridge bullet's ragged wraps and fingerprints not recomputed (`/dune:dune-map update`); a note on `send`'s `pending` once the writer is gone; the history-row test's reliance on equal `at` for its order; `use` inside the new test body; a writer that has ended still reads as kept on the page.
- Phase 6 review, not acted on: `HistoryReport` infers the row kind from `server == None` (removal failed) and `Outcome::Removed` (withdrawn); every report today fits, but an explicit kind on `RefreshReport` would not depend on it (rust, principles). `FLUSH_BOUND` equals `BUSY_TIMEOUT` (2 s each, plan-fixed), so an operator's row waiting the full busy timeout may be cut off by the flush bound (rust). The history file, like `identity.sqlite` and `editor.sqlite`, is created under the umask, not 0600 (security; decide once for all three). The schema's CHECK lists and the not-yet-written kinds `refresh_refused`/`override` and `detail` (plan schema) need a table rebuild to change (principles). Simplicity: a `Write::Flush` marker could replace the pending counter and Condvar; `RawEvent` could fold into one row mapper; `RefreshSizes`/`EventSizes` duplicate. `trigger` (metric) vs `vre_bridge.trigger` (log field) naming (observability). `detail` is free text guarded by prose only (security, dune).

- Phase 7: chunk SHAs after the review rounds' autosquash: 7.1 71b6f695 (unchanged), 7.2 97a7e14f → ca5f24fd, 7.3 90d7d310 → b945eb10, 7.4 9a5d1dff → b1827c5e, 7.5 e3b0c0ff → c1d1b6ff.
- Phase 7 review, not acted on (plan- or design-decided): one pager link "Older entries" and no Newer link (P8); an empty table with bare headers when nothing is recorded (REQ-B.4a); the no-history line replaces the Recent activity section, h2 included (P29a); blank cells for no project or no By, and the `›` glyph (the History artboard).
- Phase 7 review, not acted on (Suggestions): `role="search"` on the filter form and `<time>` for the When cell; a canonical `page` parse (`+2`, `0002` accepted today); a cap on `page`; a malformed query string answers axum's 400, not the bridge 404; the `ShownBy` mirror enum; a test for the 2 s names timeout (a never-answering `Directory` under paused time); `parse("remove ")` accepts an empty shortcode; an interrupted latest refresh hides an older failure in the seeded last outcome; the `mt-3` on the inactive page's View history link.
- Phase 7 re-review, not acted on: `OverrideDetail::to_detail` has no production caller until Phase 12 writes override rows (simplicity asked to drop it; kept as the one owner of the grammar the dune review asked for, used by the reader's test fixture).

- Phase 8: chunk SHAs after both review rounds' autosquash: 8.1 35665e1c, 8.2 3b8d6d17 (unchanged), 8.3 12d41312 → 09e957d2, 8.4 2400edfa → dd584059 (final).
- Phase 8 review, not acted on (Suggestions, cap reached): `read_record`'s `unreadable` closure and `parse_lines`' inner closure could be free functions (simplicity Warnings judged readability nits); the unparsed-line warning names no line number; a blank line in a hand-edited record warns on every run; ignored-line warnings repeat on every run until the record is rewritten; a duplicate line for one generation is resolved first-wins; no test at exactly 5 minutes ahead; `current_generation`'s `Option<Vec>` could be an enum; `write_generation`'s `#[allow(clippy::too_many_arguments)]` vs a parameter struct; a forward clock jump expires every replaced generation at once; `.replaced` is named only in vre-bridge-store, not in `shared-stand-in`; `ReadyToken::previous_generation` doc could say it is informational; the plan and PRD still name `delete_generations_except` as a `lib.rs` function (historic specs, left as is).
- Phase 8: the executor once ran a `cd … && python3 - <<EOF` command, against the brief's shell rules; it changed nothing beyond the intended edit.
- Phase 9 review, not acted on (Suggestions): `trigger` and `event_key` travel as two parameters through `refresh_guarded`/`give_up`/`report_unrefreshed` (an `Origin` value would bind them); the page refresh's request line shares no trace with the background refresh's `refresh ended` line (an `event_key` field or an instrumented span would join them); `forbidden`'s log message says "page" for a refused `POST` too; `?notice=` is a stateless flash, shown again on reload or a shared link; a lock that cannot be taken redirects without a notice (the row's "Last refresh failed: store" line says it); any staff account can append `refresh_refused` rows (pruned after 30 days like every row); the running line could hint at reloading.
- Phase 9: browser checks of the Refresh button (target size, border and text contrast, focus ring) and the Info notice's contrast are for the final review's browser pass.

## Owner decisions

- After Phase 2: the owner approved a UI design (`design/`); PRD *Decided* 11–17 and plan P24–P30 (P6, P8–P10, P15,
  P16 revised) fold it in. Phases 3, 4, 5, 7, 9 and 12 were rewritten to match; Phases 1 and 2 are unchanged.
- provisional (session, after Phase 3; alternatives: keep the verbatim reason; show variable plus a generic cause):
  the inactive page names only the variable and a fixed, generic cause; the full reason (paths, io errors) goes to the
  log alone. The owner's decision was "the page says so with the reason, naming the variable", so the verbatim reason was
  wider than decided. Applied in Phase 4.
- provisional (session, after Phase 3): the pending-removal line stays on the status page, as the approved Main and
  Refreshing artboards show it, where the plan text drops it.
- provisional (session, after Phase 3): the drift banner keeps a short list of what differs, though the Overrides
  artboard omits it; the owner's original ask was that the banner says what changed.
