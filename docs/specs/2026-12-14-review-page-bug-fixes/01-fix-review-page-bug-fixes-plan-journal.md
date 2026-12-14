---
plan: docs/specs/2026-12-14-review-page-bug-fixes/01-fix-review-page-bug-fixes-plan.md
target_repo: dsp-repository (worktree .claude/worktrees/agent-a5bd9a29a068356fa)
base_commit: f27a6eed
branch: test/phase1-ii-opus
started: 2026-12-14
problem: >
  RDU's review page has three bugs: contributors and funders in the in-place editor show an id and
  "No person or organisation with this id" because the editor gets no agent scope (DEV-8511); "Not
  now" on the Request changes and Reject prompts does nothing while the required note is empty
  (DEV-8174); Add and Remove in the in-place row editor only save, because the review form posts a
  fixed URL and no review row routes exist (DEV-8173).
symptoms:
  - "person-427 — No person or organisation with this id — pick one from the list." on every contributor of a submission proposing its people
  - "Not now" with an empty note sends no request; the browser shows "Please fill out this field"
  - Add on a review row editor posts /review/{shortcode}, answers 200, and the row count stays the same
status: complete
---

# Execution Journal: 01-fix-review-page-bug-fixes-plan

## Repos

| repo | base_commit | branch | merge_strategy | status | pr |
|------|-------------|--------|----------------|--------|----|
| dsp-repository | f27a6eed | test/phase1-ii-opus | rebase | in-progress | — |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|-------------------|
| 1 | reviewed | dsp-repository@c0fc8bc1 | 0 |
| 2 | reviewed | dsp-repository@b6025694 | 1 |
| 3 | reviewed | dsp-repository@6ed97b08 | 1 |

## Chunk queue

| id | phase | goal | files | status |
|----|-------|------|-------|--------|
| 1.1 | 1 | ReviewView.agents threaded into editor(); two handler tests; review.md line | web/src/pages/review.rs, web/src/handlers/review.rs, docs/src/editor/review.md | complete |
| 2.1 | 2 | drop `required` on the note; tag-level rendering test; comments; review.md; commit review-not-now spec + 0820 code | web/src/pages/review.rs, docs/src/editor/review.md, web-e2e-tests/tests/review-not-now.spec.ts, web-e2e-tests/playwright.config.ts | complete |
| 3.1 | 3 | submitter_first, default save submit, row routes and handlers, extracted save, tests, snapshots, docs, E2E spec + 0826 code | web/src/pages/review.rs, web/src/handlers/review.rs, web/src/handlers/mod.rs, web/src/routes.rs, web/src/pages/snapshots/*review_diff*.snap, docs/src/editor/review.md, docs/src/editor/routing.md, web-e2e-tests/* | complete |

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | b6025694 | ReviewView carries the review AgentScope into editor() as Rows.agents; two handler tests (proposed + published contributor, published funder) fail with the scope removed | none |
| 2.1 | dsp-repository | complete | 3fe6a198 | note textarea loses `required` (Datastar 1.0.2 validates the whole form and ignores formnovalidate); tag-level rendering test fails with `required` restored; review-not-now.spec.ts + 0820; review fix amended: stale `finish` doc comment | none |
| 3.1 | dsp-repository | complete | f4124ce3 | submitter_first on #review-form, hidden default save first, review row routes + handlers over a shared `record` save, 7 handler tests failing with routes pointed at act, snapshots, docs, review-row-controls.spec.ts + 0826 | none |
| 3.2 | dsp-repository | complete | f4124ce3 (amended) | review fix round: clippy result_large_err, one render path (saved folded into region), filter derived inside, comment trim, stored-substitute assertion after save-with-blank-row, ARCH-MAP route list | none |

## Deferrals

- eng:test-browser (eng.yaml verify, offer: ask): deferred to the caller's final gate (implement-independently step 6).
- `just test-e2e-editor` and `just check && just test`: run at the caller's final gate on 2026-12-14, all passed (`just test`: 115 Bazel tests plus the gate-script tests; `just test-e2e-editor`: 151 passed, 2 skipped, both new specs included).
- eng:test-browser did not run at the final gate (no dev server was running), so the keyboard pass on the Reject prompt is still open.

## Deviations

- none

## Side findings

- Phase 1: review checkpoint, 9 sonnet reviewers (consistency, simplicity, dune, maud-datastar, rust, reference, security, accessibility, ivan): no Critical or Warning. Scoped clippy on //areas/deposit/editor/web/... clean. Suggestion not acted on: ReviewView.agents could be a plain reference (only the test fixture passes None).
- Phase 2: review checkpoint, same 9 reviewers. Fixed (amended into 3fe6a198): stale `finish` doc comment still citing a `required` attribute (consistency, security). Dismissed: a constraint-invalid `type="date"` or year `pattern` in an in-place editor also blocks every submit including "Not now" (maud-datastar Warning); the section form keeps validation on deliberately so a half-typed date is not saved as cleared (pages/section.rs module doc), the browser reports the invalid control, and `novalidate` was rejected in the plan; on the end-of-run list. Not acted on: add `aria-required` (accessibility Suggestion; docs/src/editor/rendering.md forbids it, hint is linked), delete the rendering test as redundant with E2E (simplicity Warning; it is the only guard that runs in `bazel test`), harden token match against `required=""` (rust Suggestion).

- Phase 3: review checkpoint, same 9 reviewers plus scoped clippy (failed: result_large_err). Fixed in one round (amended into f4124ce3): clippy, ARCH-MAP route list stale (dune, consistency), saved/region duplication, derived filter parameter, comment volume over 10% (simplicity), missing storage assertion (rust). Plan text corrected ("non-reverted"). Deferred to end-of-run list: focus falls to the document after Remove (accessibility, pre-existing, shared widget with the section form); agent "Change"/role/search intents inside review editors still fall through to a save (maud-datastar, out of scope). Not acted on: a refused row action re-renders the stored rows (rust Suggestion; same as a refused save); no `review.intent` on the row-action span (rust Suggestion); ARCH-MAP fingerprints not refreshed (`/dune:dune-map update` not run; no gate checks them).

- Final review (consistency, simplicity, dune over the full diff): fixed as fixups autosquashed into their commits: the routes.rs comment still claimed one POST URL per submission beside the new row routes (consistency Warning); the Datastar validation fact restated in `finish` and the test doc (simplicity Warning, trimmed to a pointer). Not acted on: the submitter/formaction rationale in diff_form, the module doc and review.md (one sentence each, kept); `Answer` shape and `posted` passed twice (simplicity Suggestions).

## Owner decisions

- 2026-12-14, provisional: intake answered by the session (autonomy: decide). Continue on test/phase1-ii-opus; run all three phases; defer browser and E2E checks to the final gate; merge strategy rebase (repo CLAUDE.md); no push, no PR.

## Closeout

- root_cause: DEV-8511: `pages/review.rs::editor()` built a default `widgets::Rows`, so the agent scope the handler already built (`AgentScope::with_proposals`) never reached the in-place editor and every agent id rendered as unresolved. DEV-8174: the note textarea was `required`, and Datastar 1.0.2's form-mode fetch runs `checkValidity()` on the whole form and ignores the submitter's `formnovalidate`, so "Not now" (a submit in the same form) sent nothing. DEV-8173: the review form posted a fixed URL; Datastar's `preventDefault` drops the submitter's `formaction`, the editor gave row controls no review URL, and no review row route existed, so every Add/Remove was a plain save.
- investigation: the issues' first suggested fix for DEV-8174 (`formnovalidate`) was checked against the vendored bundle before planning and does not work; `novalidate` on the form was rejected because the section form deliberately keeps validation on for half-typed dates. Both E2E bugs were reproduced on main with new specs before any code changed (no post on "Not now"; 2 rows where 3 expected after Add). Spec review found that honouring `formaction` makes Enter press the first row control, which added the hidden default save.
- solution: the view carries the review's agent scope into `editor()`; the note loses `required` (server enforcement unchanged); `#review-form` posts `submitter_first()`, the editor gives row controls `/review/{shortcode}/fields`, two Rdu+Enhanced POST routes share the save path (`record`) with `act`, and a hidden save is the form's first submit.
- prevention: two handler tests for agent names; a rendering test pinning no `required` on the note; seven handler tests for row actions; the first submit in `#review-form` is a save; E2E specs review-not-now (0820) and review-row-controls (0826, including Enter). Pattern: any Datastar form with row controls needs `submitter_first()` and a default save first; any `required` control inside a Datastar form blocks every submit of that form.
