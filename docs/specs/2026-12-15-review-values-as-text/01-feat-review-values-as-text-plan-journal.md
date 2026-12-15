---
plan: docs/specs/2026-12-15-review-values-as-text/01-feat-review-values-as-text-plan.md
target_repo: /Users/mpro/repos/dasch_swiss/dsp-repository/.claude/worktrees/agent-a6e9efea356bd0298
base_commit: c665b35c
branch: test/phase2-marcin
started: 2026-12-15
problem: >
  On RDU's review page lists and nested values read "1 entry" / "5 entries" (value_markup falls through to count_summary for anything not a string or language map), and the same renderer shows the depositor's locked and accepted fields as counts; the Submitted column renders the full edit form for every editable changed row; and a field empty on both sides has no row, so a reviewer cannot see that a field needed before publication is missing (DEV-8513, DEV-8514, DEV-8521).
symptoms:
  - Review rows for attributions, keywords, disciplines, spatial coverage read "N entries"
  - The top-level accessRights row is labelled with the raw key "accessRights"
  - A field absent from both sides, such as Contact point, has no review row
status: complete
autonomy: decide
---

# Execution Journal: 01-feat-review-values-as-text-plan

## Repos

| repo | base_commit | branch | merge_strategy | status | pr |
|------|-------------|--------|----------------|--------|----|
| dsp-repository | c665b35c | test/phase2-marcin | rebase | local, not pushed (run forbids remote writes) | — |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|-------------------|
| 1 | reviewed | dsp-repository@927fedd6 | 2 |
| 2 | reviewed | dsp-repository@d09111e7 | 1 |
| 3 | reviewed | dsp-repository@0bf9fb2b | 1 |

## Archived phases

- Phase 1: 11 chunks, ids 1.1 to 1-review-2b, highest number 1.6, in 01-feat-review-values-as-text-plan-journal-archive.md
- Phase 2: 7 chunks, ids 2.1 to 2-review-1c, highest number 2.4, in 01-feat-review-values-as-text-plan-journal-archive.md
- Phase 3: 7 chunks, ids 3.1 to 3-review-1c, highest number 3.4, in 01-feat-review-values-as-text-plan-journal-archive.md

## Chunk queue

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-----------|------------|------------|------------|---------|----------|

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| final-1a | dsp-repository | done | 6e25ea6a | F1: `ReviewRow::is_empty` reads the published value once reverted; test pins both directions (fixup onto 7af732e9) | — |
| final-1b | dsp-repository | done | b9df354f | F1 docs: review.md defines an empty row by its committed value (fixup onto 374bcf16) | — |
| final-2 | dsp-repository | done | 8168bf4a | F2: `language_list` leaves out a placeholder line through `is_shown`; test (fixup onto 06390dd1) | — |
| final-3 | dsp-repository | done | 02e2e9f0 | F3: `reference` returns `None` when neither text nor link is shown, so it renders structurally; test (fixup onto 06390dd1) | — |
| final-4a | dsp-repository | done | fcfd30ec | F4: `review_rows` skips the absent `secondaryUrl` row where a `url` array holds the secondary; test with a one-element canary (fixup onto 5e2c6db1) | — |
| final-4b | dsp-repository | done | 53466ea0 | F4 docs: review.md names the skipped `secondaryUrl` row (fixup onto 374bcf16) | — |
| final-5a | dsp-repository | done | ff92172c | F5: unpublished banner reads "Every field with a value below is new"; test and snapshot (fixup onto 5e2c6db1) | — |
| final-5b | dsp-repository | done | 4cac74e3 | F5 docs: review.md's unpublished section explains the banner wording (fixup onto 374bcf16) | — |
| final-6 | dsp-repository | done | 405b9245 | F6: the original value group's name id moves to a span around the visible caption; test (fixup onto 553678fd) | — |
| final-7a | dsp-repository | done | 94e41482 | F7: "Edit" summary gets `py-1` (~28px target, WCAG 2.5.8); snapshots re-accepted (fixup onto 184e705f) | — |
| final-7b | dsp-repository | done | 2ebd2213 | F7: "What the depositor submitted" summary gets `py-1` (fixup onto 553678fd) | — |
| final-8a | dsp-repository | done | 994320c9 | F8: pure move of the read-only renderer and its tests from form/widgets.rs to form/read.rs, callers import from it (fixup onto 06390dd1) | — |
| final-8b | dsp-repository | done | 7dee6ecc | F8 docs: review.md, project-form.md and the editor CLAUDE.md name form::read (fixup onto 29c98596) | — |
| final-r1a | dsp-repository | done | 8c708aa4 | re-review (simplicity Warning, dune DUNE-001): the four grant labels move to form::read so read no longer imports widgets (fixup onto 06390dd1) | — |
| final-r1b | dsp-repository | done | 07170320 | re-review (dune, consistency): form::read's module doc names the entity form's read-only address as a consumer (fixup onto 06390dd1) | — |
| final-r1c | dsp-repository | done | aa14b2be | re-review (consistency Warning): review.md says a reverted row's "Not set" is the Published column's (fixup onto 374bcf16) | — |

## Deferrals

- verify `eng:test-browser` (areas/*/*/web/**) and the E2E suite deferred to the final review at intake.

- Phase 1: ARCH-MAP.md's editor-web entry does not name `form::widgets::read_only_value` / `Reading` as the one read-only value renderer (dune-reviewer DUNE-001, Warning). ARCH-MAP is owned by `/dune:dune-map`, which this executor may not load: run `/dune:dune-map update` before ship.
- Phase 1: the phase's fixup commits (b1ed5913, f64f31b4, 01fa8a14, 5bab9f08) do not autosquash cleanly onto their targets (later chunks touched the same hunks); per D7 the finalizer collapses Phase 1 into the one DEV-8513 commit anyway.
- Phase 2: ARCH-MAP.md's `areas/deposit/editor` fingerprint is stale after this phase's changes under areas/deposit/editor/** (dune-reviewer DUNE-001, Warning); covered by the same `/dune:dune-map update` before ship as the Phase 1 entry above.
- Phase 2: contrast of the "Edit" summary (text-primary-700) on the changed row's bg-success-50 and on white, its focus ring, and the 320px reflow are unmeasured (accessibility reviewer, estimated ~8:1); for the deferred `eng:test-browser` verify.
- Phase 3: final-review fix round: the F8 move (994320c9) and the F2/F3/label fixups target 06390dd1, but later commits edit the moved region (DEV-8521 7af732e9 adds `member_field`; Phase 1 fixups b1ed5913, 8b395a97), so `--autosquash` will conflict there; per D7 the finalizer collapses each issue into one commit, and the DEV-8513 commit then holds `form/read.rs` with the DEV-8521 lines appearing in the DEV-8521 commit.

## Deviations

- Phase 1: provisional: an agent in a read-only value is named through `entity::entity_labels` ("Ada Lovelace (person)", id tiebreak on equal names), following areas/deposit/editor/CLAUDE.md's naming rule; set aside: the bare `Agent::label` the editable picker card shows. Commit 06390dd1.
- Phase 1: provisional: on the review page a value's group is named by the row label plus its column caption (`aria-labelledby="review-x-label review-x-published"`), extending the plan's accessibility row ("a group labelled by the field label") after reviewers found three identically named groups per row; set aside: the label alone. Commits f64f31b4, 8b395a97.
- Phase 1: provisional: `OLD_VALUE` exempts links from the grey and strikes them itself, so a published link stays recognisable; set aside: leaving links grey and unstruck (the Mosaic link is inline-flex, which the wrapper's strike does not reach). Commit f64f31b4.

- Phase 3: proposed: a changed row whose submission cleared a field (e.g. `contactPoint` published `["person-001"]`, submitted `[]`) keeps its tier pill and "Needed before publication" badge after the reviewer chooses Revert, beside "Reverted — keeps published", although the committed value is then the published one (maud-datastar, rust, consistency and accessibility reviewers). As decided (D5: "any row whose outgoing value is empty"), `is_empty` reads `outgoing()` = substitute or submitted, which the Submitted column also shows. Proposed: under `Decision::Revert`, read emptiness from `published` (a one-line change in `ReviewRow::is_empty`, pages/review.rs). Recommendation: take it. Not committed.

- Phase 3: committed: the plan says an empty row "shows its label through `widgets::labelled` (with the tier pill)"; the pill now renders beside the label `strong` through `widgets::tier_pill` (`labelled` uses the same helper), because the label's id is what `aria-labelledby` names the row's value groups by, and a cleared row's populated Published group read "Contact point Recommended Published" (accessibility reviewer). Visible result unchanged: label, then the tier pill. Set aside: the label with the pill inside, and showing the pill only when both sides are empty. Commit b8fb889a.
- Phase 3: provisional: D5 as decided flags "any row whose outgoing value is empty"; committed: a reverted row is empty by its published value (the value it keeps), any other row by its submitted value or substitute, so a cleared-then-reverted `contactPoint` loses its tier pill and "Needed before publication", and an empty-published, filled-submitted, reverted one gains them. Reason: final review F1, read under the session's provisional owner decision (## Owner decisions). Set aside: the outgoing value whatever the decision. Commits 6e25ea6a, b9df354f, aa14b2be; answers the open Phase 3 proposed deviation above.

## Side findings

- Phase 3: the plan's example of an empty Optional field, `provenance`, is `Recommended` in the registry; the unit test uses `alternativeNames` (Optional) instead.

- Phase 1: `editor_core::form::obligation::has_value` was made public in 06390dd1 (the renderer's emptiness rule); Phase 3's checkbox that makes it public finds that part done.

- Phase 1: depositor views render an agent id nothing holds as "<id> (not found)", and with no scope the bare id, as the plan's Technical Considerations decide ("the depositor's views resolve every id their own draft references"); dune DUNE-002 and security flagged it against the depositor id rule in areas/deposit/editor/CLAUDE.md. Not changed: the depositor's own editable picker already shows the same id, and the vocabulary test's fixtures name every agent. Recommendation for the owner: keep.
- Phase 1: suggestions not taken: split `read_only_value` out of widgets.rs into its own module (dune, the entity<->widgets module cycle); `stated` taking the whole `Rows` for two fields; a precedence test for `Precedence::Published` in widgets.rs; a reference's link labelled by its text rather than its URL (the reviewer needs the address); O(n^2) `entity_labels` on huge agent lists (bounded by the form's 250-value cap); label ids built from unknown JSON keys with spaces break `aria-labelledby` (hand-edited keys only).
- Phase 1: after the second fix round (cap reached), suggestions left: `read_value` in pages/review.rs takes six parameters and caption parts are `&str` constants rather than a type (dune, simplicity); the doc above the caption constants attaches to `LABEL` only; `{prefix}-label` is still hand-formatted in widgets.rs `stated_row` and section.rs `substitution`; contributor roles are filtered on blank, not on placeholder, so `contributorType: ["MISSING"]` would read ": MISSING" (consistency; no corpus case checked).
- Phase 2: the year control (`dataPublicationYear`, pattern="[0-9]{4}" maxlength="4") is the one validity constraint in the review's in-place editors; Datastar's checkValidity before every post means a reviewer who types an invalid year and then closes its Edit disclosure gets every save on the page silently refused (no visible message). Accepted and pinned by `no_in_place_editor_carries_a_new_validity_constraint` (ddfe54c1); fixing it needs either client-side handling (D3 rules out client state) or dropping the pattern (an invalid year would then ship, nothing server-side checks it). Recommendation for the owner: accept; revisit only with a server-side year format finding.
- Phase 2: security reviewer noted that an unsaved edit in an editor the reviewer has closed still posts while the text reading above shows the last saved value (closed <details> posts by D3's design). Not changed; reviewer-initiated, no attacker path.
- Phase 2: suggestions not taken: fold `row_values` and `entity_member_row`'s one-column/two-column layout into a helper (all reviewers: wait for a third caller); `published` computed eagerly for a New entity member (row.published is None for New, so no work); the module doc of pages/review.rs not mentioning the Edit disclosure; a test for a Change proposal whose published body is missing; `nameSubmitted`'s adjacency selector in review-decisions.spec.ts; a "New" explanation for the single Proposed column (the row's header carries the "New" badge).
- Phase 2: re-review suggestions not taken (no Critical or Warning): `ReviewRow::id`'s doc names [`LABEL`] or a value caption but not the new `EDIT` part; `editDisclosure` in web-e2e-tests/tests/support/review.ts does not name its producer (`ReviewRow::id(EDIT)` in pages/review.rs); the validity test's accepted year string mirrors `text_field(..).year()` without naming it, shadows `view`, and covers agent fields without an agent scope; the handler test's revert comment repeats core/src/review.rs's.

- Phase 3: suggestions not taken: a structural `needed_before_publication: bool` on `Field` instead of reading the hint (ivan, rust, security; the hint is the owner's decided source, D6); per-row `to_lowercase` allocation (negligible); headings or `role="group"` per review row now that "Show every field" lists every registry field (a11y, pre-existing structure); a connecting sentence between "changes nothing" and flagged rows, and the note's "identical to what is published" on an unpublished project (a11y, pre-existing wording, D5 keeps it unchanged); appended rows for display-only members (`id`, `pid`, `howToCite`, `imageCredit`) may read as noise under "Show every field" (rust; per plan "every registry field"); a server test posting a decision for an appended field (security; `a_decision_on_a_field_the_submission_does_not_change_is_ignored` covers it); page tests asserting bare words like "Recommended" (rust); the "no gate sees these rows" reasoning is in three places (simplicity; the plan asked for the core module doc). "Recommended" beside "Needed before publication" for the four flagged fields reads as two tier statements (a11y): both are the owner's D5 design; for the owner.

- Phase 3: re-review suggestions not taken (no Critical or Warning): `ReviewRow::absent`'s "The only way such a row is made" is unenforced (fields are pub, test rows use literals; dune, simplicity), and tests use `..ReviewRow::absent(..)` as a base for rows holding values; `ReviewRow::member_field` beside the `registry` field and `widgets::member_field` are near-homonyms (dune); the flag has no CONTEXT.md entry of its own, only the disclaimer under Obligation (dune); the handler test's `row_header` slice relies on the row being unchanged, and page tests match bare "Recommended" (consistency). Consistency's Warning that the plan (Technical Considerations accessibility table, Phase 3 item 4) still names `widgets::labelled` for the pill is the committed deviation above (b8fb889a); the plan text is left for the owner.
- Phase 3: final-review re-review suggestions not taken: the "Change roles" `<summary class="cursor-pointer text-sm">` in widgets.rs has the same ~20px target F7 fixed on the review page (consistency; outside the review surface, a one-class fix if 2.5.8 is applied form-wide); `held_in_url`'s doc says "in its `url` array" though `url_slot` also reads a `secondaryUrl` member (that case already has a diff row, so the check is right); a reverted row's Submitted column still shows the submitted value beside a flag that follows the published one, optional caption "Submitted (not kept)" (a11y, consistency; documented in review.md instead); dropping the consumer list from `form::read`'s module doc (simplicity; kept, the brief asked for it, completed with the entity address instead); `py-1` in the built CSS is unmeasured, for the deferred `eng:test-browser` verify.

## Owner decisions

- 2026-12-15, provisional: final review F1, which value decides whether a review row is empty (tier pill, "Not set" flag, "Needed before publication"). Answer: D5's "outgoing value" reads as the value the row would commit, the published value when the row is reverted, otherwise the submitted value or the substitute. Alternative set aside: the submitted value or substitute whatever the decision (as Phase 3 committed it). Into the brief's decided_behaviours D5; committed 6e25ea6a, b9df354f; answers the open Phase 3 proposed deviation on `contactPoint` cleared and reverted.

## Closeout

- root_cause: The read-only renderer knew strings and language maps only and fell back to a count for everything else, and it was shared by the review page and the depositor's locked fields; the review page rendered the depositor's control as the Submitted value; and the review rows were the union of top-level members, so a field absent from both sides had no row.
- investigation: The shape enum already describes every stored JSON shape, so dispatching on it covers project and entity fields alike. `data-preserve-attr` in the vendored Datastar reads the incoming element's list, so `open` is preserved only where the server does not force it. Reviewers found a reverted row flagged by its submitted value, placeholders inside language maps, empty references, and a stray secondary-URL row; all fixed.
- solution: `web/src/form/read.rs` renders every value by shape, agents named through `entity_labels`; the review page shows values as text with a per-row server-rendered "Edit" disclosure and collapses the Published column where nothing is published; the handler appends rows for registry fields neither side holds, and empty rows carry their tier pill and, for the four fields needed before publication, a Warning badge.
- prevention: Unit tests per shape and for wrong-shape values, the depositor vocabulary test on a locked section, review-page tests for the disclosure, the collapse, empty rows and reverted rows, a pinning test for the needed-before-publication set, and E2E for the disclosure's morph behaviour and keyboard path.
