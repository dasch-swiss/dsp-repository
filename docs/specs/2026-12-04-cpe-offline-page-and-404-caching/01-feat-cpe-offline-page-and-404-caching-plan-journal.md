---
plan: docs/specs/2026-12-04-cpe-offline-page-and-404-caching/01-feat-cpe-offline-page-and-404-caching-plan.md
target_repo: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/cpe-easy-hardening
base_commit: 30e4b16b
branch: feature/dev-8027-cpe-offline-page-and-404-caching
started: 2026-12-04
problem: >
  A CPE project that failed to activate answers 503 with the plain page that CPE also answers before
  activation, although ADR-0007 decides the offline page is a designed page (DEV-8027). The other 404s
  of a served project carry no Cache-Control, so a cache may keep them across a re-activation
  (DEV-8028, point 5). ADR-0013 in dsp-incubator awaits the owner's acceptance, now decided (DEV-7802).
status: complete
autonomy: decide
---

# Execution Journal: 01-feat-cpe-offline-page-and-404-caching-plan

## Repos

| repo | base_commit | branch | merge_strategy | status | pr |
|------|-------------|--------|-----------------|--------|----|
| dsp-repository | 30e4b16b | feature/dev-8027-cpe-offline-page-and-404-caching | rebase | shipped | https://github.com/dasch-swiss/dsp-repository/pull/671 |
| dsp-incubator | dfa37550 | feature/dev-7802-accept-adr-0013 | squash | shipped | https://github.com/dasch-swiss/dsp-incubator/pull/677 |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|--------------------|
| 1 | reviewed | dsp-repository@a2d6299c | 1 |
| 2 | reviewed | dsp-repository@5a3de8ce | 0 |
| 3 | reviewed | dsp-incubator@dfa37550 | 0 |

## Archived phases

- Phase 1: 2 chunks, ids 1.1 to 1-review-1, highest number 1.1, in 01-feat-cpe-offline-page-and-404-caching-plan-journal-archive.md
- Phase 2: 1 chunk, id 2.1, highest number 2.1, in 01-feat-cpe-offline-page-and-404-caching-plan-journal-archive.md
- Phase 3: 1 chunk, id 3.1, highest number 3.1, in 01-feat-cpe-offline-page-and-404-caching-plan-journal-archive.md

## Chunk queue

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1-final-review-1 | dsp-repository | done | 9958adf3 (fixup of 2b4bce3a, autosquashed) | fix: docs/src/cpe/operations.md names the offline page of a failed project among the pages served `/cpe/_static/…` (final-review Warning, consistency-reviewer) | — |

## Deferrals

## Deviations

## Side findings

- Phase 1: ARCH-MAP.md fingerprints of cpe-web, cpe-components and cpe-server are stale after commit 2b4bce3a (dune-reviewer). Its text stays true ("answers 503 on its own prefix"); a refresh is `/dune:dune-map update`'s job, for the session or the owner before ship. Optional: the map's cpe-server entry could name the two 503 pages (plain before activation, offline page after).
- Phase 1: review suggestions not taken: drop the URL-walking page.rs test or one of the two offline-page snapshots (simplicity); noindex meta on the offline page (rust; a 503 is not indexed); docs/src/cpe/operations.md failure table could mention the offline page (consistency).
- Phase 2: review suggestions not taken: trim the layer's unit tests and the 200-file test (simplicity; both are plan items); drop the fallback's own no-store or name the layer beside it at router.rs ~510/612 (dune, ivan, consistency; the plan keeps the explicit header); a doc line on router::build saying load_all adds no_store_on_not_found, so a new caller of build must too (dune); a HEAD case in a_served_projects_404_is_not_stored_either (rust).
- Phase 2: no 404 site was dropped from the tests: the _sort fragment 404 is reached by a resource-list without an id; the _facets, _search and _compound 404s are registration-guard branches no valid config reaches, covered by the same layer (for the PR body).
- Phase 3: ADR-0013's status line (plan wording) says "Supersedes ADR-0001 (crate layout)." while ADR-0001 reads Accepted/amended and its README row "Amended (2026-10-23: no own engine crates)" (consistency-reviewer Warning, verified). Not fixed: the wording is the plan's, the claim predates this change (it was conditional, "at that point"), and ADR-0001's 2026-10-23 amendment already defers to ADR-0013 while its bin-crate layout stays live. Owner options: keep; narrow to "supersedes ADR-0001's own-engine crate layout"; or mark ADR-0001 superseded in its record and index.

## Owner decisions

- none

## Closeout

- Shipped as dsp-repository #671 (three phases, two code commits) and dsp-incubator #677 (one docs commit), both drafts.
- Final review: consistency, maud-datastar (with accessibility) and rust (with security) over the whole diff; one verified Warning (operations.md static-files list), fixed in 9958adf3. Rust suggestions not taken: drop the shell.css absence assertions, reword the comment of a_served_projects_404_is_not_stored_either.
- Final verification: just check, just test, just test-e2e-cpe (135 passed, 15 skipped), and an agent-browser check of the offline page on a local access-server with Incunabula made to fail (headers, light/dark, 320 px, de, keyboard): all pass.
- Open for the owner: ADR-0001 supersession wording (Phase 3 side finding); ARCH-MAP fingerprints stale (Phase 1 side finding).
