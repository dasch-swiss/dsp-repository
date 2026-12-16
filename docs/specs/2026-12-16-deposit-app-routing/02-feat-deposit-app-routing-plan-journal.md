---
plan: docs/specs/2026-12-16-deposit-app-routing/02-feat-deposit-app-routing-plan.md
target_repo: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/bridge-dashboard
base_commit: 7cbfc4d1
branch: feature/dev-8593-deposit-app-routing
started: 2026-12-16
problem: >
  The deposit host serves two apps (the metadata editor and the VRE bridge) since DEV-8575, but only the
  bridge has a base: the editor owns the root. The editor's pages move under /editor, each app's base is
  declared once in deposit-shell, and the old editor paths answer 308 until DEV-8594 removes them.
status: in-progress
autonomy: decide
---

# Execution Journal: 02-feat-deposit-app-routing-plan

## Repos

| repo | base_commit | branch | merge_strategy | status | pr |
|------|-------------|--------|----------------|--------|----|
| dsp-repository | 7cbfc4d1 | feature/dev-8593-deposit-app-routing | rebase | in-progress | — |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|-------------------|
| 1 | reviewed | dsp-repository@79956269 | 0 |
| 2 | reviewed | dsp-repository@2cc67860 | 0 |
| 3 | reviewed | dsp-repository@5caee5a0 | 0 |
| 4 | reviewed | dsp-repository@712d2dcc | 0 |
| 5 | reviewed | dsp-repository@fef18225 | 0 |
| 6 | reviewed | dsp-repository@d415d610 | 1 |

## Archived phases

- Phase 1: 2 chunks, ids 1.1 to 1.2, highest number 1.2, in 02-feat-deposit-app-routing-plan-journal-archive.md
- Phase 2: 5 chunks, ids 2.1 to 2.5, highest number 2.5, in 02-feat-deposit-app-routing-plan-journal-archive.md
- Phase 3: 1 chunk, id 3.1, highest number 3.1, in 02-feat-deposit-app-routing-plan-journal-archive.md
- Phase 4: 1 chunk, id 4.1, highest number 4.1, in 02-feat-deposit-app-routing-plan-journal-archive.md
- Phase 5: 1 chunk, id 5.1, highest number 5.1, in 02-feat-deposit-app-routing-plan-journal-archive.md
- Phase 6: 4 chunks, ids 6.1 to 6.4, highest number 6.4, in 02-feat-deposit-app-routing-plan-journal-archive.md

## Chunk queue

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|

## Owner decisions

- Plan decisions D1–D7: answered: 2026-12-17, accepted as written in the plan.

## Deviations

- Phase 2: answered: 2026-12-17, accepted: the rendered-pages sweep (`editor/web/src/fixtures.rs::assert_current_paths`, run from `body_string`)
  rejects links and actions to an old editor page, not every path outside the plan's allowlist (`/`, `/editor/`, `/vre-bridge`,
  `/login`, `/logout`, `/assets`, `/vendor`). Set aside: the allowlist as written, which fails on the review surface's
  pre-existing root-relative row formactions (`/keywords/add`); fixing those, out of scope. Why: the item's stated purpose is a
  link missed by the move. Commit c251de85.
- Phase 2: answered: 2026-12-17, accepted: the shell header's "no editor link" assertions keep `!contains("/projects")` instead of the plan's
  `/editor/projects`: the plan's reason is mistaken (`/editor/projects` contains `/projects`, so the existing check already
  fails on it) and the kept form is strictly stronger. Commit e6e40827.

## Deferrals

## Side findings

- Phase 1: review (rust, consistency, code-simplicity; one round): no verified Critical/Warning naming a concrete failure, no fix round.
  Suggestions kept for later: (a) `editor_path!`/`bridge_path!` repeat the same assert body; a shared helper would need a
  third `#[macro_export]` (`$crate::app_path!`), so left as is (simplicity reviewer rated it Warning, no failure named);
  (b) `shell/src/apps.rs` tests lack a blank line between the two `#[test]` fns, fold into the Phase 2 deposit-shell
  commit or the finalizer's comment pass; (c) `apps.rs` module doc says every path of either app is built from it,
  true for the editor only once Phase 2 lands; (d) `vre-bridge/CLAUDE.md` could name `deposit_shell::apps` (Phase 6).
- Phase 2: (b) and (c) of Phase 1 settled in e6e40827 (blank line added; the module doc is true once this phase lands).
- Phase 2: the review surface renders read-only repeatable rows with an empty rows action (`pages/review.rs`, `Rows { ..Default }`),
  so their add/remove buttons carry root-relative formactions such as `/keywords/add`, which no route answers. Predates this plan;
  the editor sweep (`fixtures::assert_current_paths`) therefore rejects only old editor pages, not every path outside the
  allowed prefixes the plan item names. Worth an issue if those buttons are reachable.
- Phase 2: the rendered-pages sweep runs on every body a handler test reads (`fixtures::body_string`), rather than on a
  dedicated list of fixture pages; the project-list text hint is pinned by its page test, since no handler test renders the
  RDU list without a published set.
- Phase 2: review (rust, consistency, code-simplicity; one round): no verified Critical/Warning in this phase's scope, no fix
  round. The simplicity reviewer's Warning (`areas/deposit/editor/CLAUDE.md` still says root-mounted) is Phase 6's checkbox.
  Suggestions kept: (a) `assert_current_paths`' text scan may false-positive later, and a future test reading an old-path body
  needs an opt-out; (b) the `|| '` marker ties the sweep to `shared_datastar`'s fallback output; (c) `page_url.rs` new test name
  carries a `test_` prefix its siblings lack, and the old-path-is-`other` pin appears twice; (d) the comment above the
  `#[cfg(test)]` assert in `navigate` restates it; (e) `shell/src/sign_in.rs` keeps generic `/projects` examples (plan says stay);
  (f) `identity/web/src/handlers/depositors.rs` doc says `POST /editor/depositors/{id}`, the route is `…/{id}/edit` (pre-existing).
- Phase 3: review (rust, consistency, code-simplicity, security; one round): no verified Critical/Warning naming a concrete failure, no fix
  round. Suggestions left for the final review: (a) code-simplicity calls three legacy.rs tests re-pins (the page_url label, already in
  page_url.rs; the no-store header; the per-viewer 403 home), but the plan's Phase 3 checklist asks for each, so they stay; (b) the module
  doc is 13 lines, at the ~12-line trigger; (c) the uri.path() fallback is reachable only for authority-form (CONNECT) targets; (d)
  OLD_BASES is a hand-kept list with no test tying it to the pre-move bases (temporary, DEV-8594); (e) the /assets/app.css check only
  asserts not-308.
- Phase 4: review (consistency, code-simplicity; one round): no verified Critical/Warning naming a concrete failure, no fix round.
  Consistency found no old editor path left except the bookmark spec's deliberate one. Suggestions left for the final review: (a)
  code-simplicity (rated Warning, no failure named): move the bookmark spec into `shell.spec.ts`'s "signed in as the depositor"
  describe and use the `page` fixture, dropping the manual context and try/finally; (b) a `new RegExp(...)` instead of the
  `pathname.startsWith` predicate; (c) the spec checks only the final URL, not the 308 itself (`legacy.rs` pins that in Rust);
  (d) Biome's re-wrap of the pre-existing over-long `started = {…}` line in shell.spec.ts is required by `just lint-e2e`, so it
  stays; (e) the suites were not run in this phase (run rules); the final review runs them.
- Phase 5: review (devops, consistency; one round): no verified Critical/Warning, no fix round. Suggestions kept for later:
  (a) docs/src/editor/operations.md:216 says "Open the preview URL from the PR comment"; the comment now has no Preview URL
  row: Phase 6 (which edits operations.md) should name the **Editor** row; (b) the preview seeds only an RDU account
  (`editor-preview@dasch.swiss`) and sets no `EDITOR_VRE_BRIDGE_*` settings, so the VRE Bridge row may not load or may
  refuse that account (not checked); (c) the comment title still reads "Editor Preview"; a rename must keep the
  `<!-- editor-preview -->` marker. actionlint is not installed; the workflow was validated by a YAML parse only.
- Phase 6: acted on in 8dc4ab1f: Phase 1's (d) (vre-bridge CLAUDE.md names `deposit_shell::apps`), Phase 2's simplicity Warning (editor
  CLAUDE.md root-mounted) and Phase 5's (a) (operations.md names the **Editor** row). Their entries also hold open items, so they stay open.
- Phase 6: review (consistency, code-simplicity, reference; one round): no Critical; code-simplicity Warnings (ADR-0004 carried
  implementation detail and repeated the `nest` reason; history wording "from before its base") fixed in one fixup round; consistency's
  legacy-row precision note fixed too. Left: (a) reference reviewer: `REQ-2.6` in ADR-0003:17 and routing.md's `/editor/states` row, and
  `REQ-2.1`/`REQ-2.2` in editor CLAUDE.md's vocabulary paragraph are spec ids on touched lines (pre-existing); (b) the `nest` reason
  still appears in routing.md, editor CLAUDE.md and ARCH-MAP (one clause each); (c) ARCH-MAP's shell entry names `apps` in several fields.
  ARCH-MAP staleness check after the refresh: every active component fresh; 314 tracked files unmapped (4 are this branch's spec files,
  the rest pre-existing), none multiply-mapped. `just commit-lint 7cbfc4d1` fails only on the `fixup!` subjects, by design.
