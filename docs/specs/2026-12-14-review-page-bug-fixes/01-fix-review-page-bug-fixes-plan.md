---
title: "fix: review page bug fixes (agent names, Not now, row controls)"
type: fix
date: 2026-12-14
author: "Marcin Procyk"
status: implemented
repository: dsp-repository
---

# fix: review page bug fixes (agent names, Not now, row controls)

## Overview

Three bugs on RDU's review page (`/review/{shortcode}`), one phase and one commit each, in one PR: DEV-8511 (contributors and funders show an id and "No person or organisation with this id"), DEV-8174 ("Not now" does nothing while the note is empty), DEV-8173 (Add and Remove in the in-place row editor only save). Phase 1 of the "RDU reviews a submission in one pass" roadmap; the later phases touch the same `pages/review.rs`.

## Problem Statement / Motivation

- **DEV-8511.** The review handler builds an agent scope that includes the submission's proposed people and organisations (`AgentScope::with_proposals`, `web/src/handlers/review.rs:860`), but the in-place editor that renders the Submitted column does not receive it: `editor()` (`web/src/pages/review.rs:1136`) builds `Rows { format_findings, ..Default::default() }`, so `Rows.agents` is `None` and every agent id falls through to `UNRESOLVED_AGENT` (`web/src/form/widgets.rs:2107`). A reviewer cannot see who gets which role or who funds the project.
- **DEV-8174.** The Request changes and Reject prompts render the note `textarea` with `required` (`confirm_note`, `pages/review.rs:978`); "Not now" is a plain submit in the same `#review-form` (`confirm_buttons`, `:993`). Reproduced on `origin/main` (E2E, below): pressing "Not now" with an empty note sends no request. The vendored Datastar v1.0.2 (`areas/deposit/editor/public/vendor/datastar.js`) runs its own `if(!form.noValidate && !form.checkValidity()){form.reportValidity();return}` in form-mode fetch and never reads the submitter's `formnovalidate`, so the issue's first suggested fix (`formnovalidate` on "Not now") would not work.
- **DEV-8173.** The review form posts a fixed URL (`datastar::post(&action).form()`, `pages/review.rs:710`). Datastar calls `preventDefault` on submit, so a row control's `formaction` is discarded and every Add or Remove posts `/review/{shortcode}` with no row intent: a plain save. `editor()` also passes no `Rows.action`, so the controls carry `formaction="/alternativeNames/add"`, and no review add/remove route exists. Reproduced on `origin/main` (E2E, below): Add posts, answers 200, and the row count stays 2.

Reproduction run (2026-12-14, unfixed `origin/main` at `f27a6eed`, `review-not-now.spec.ts` and `review-row-controls.spec.ts`): "Not now closes Reject's prompt while the note is empty" timed out waiting for any `POST /review/0820`; "Add appends a row …" failed `toHaveCount(3)` with 2 received.

## Proposed Solution

- **DEV-8511:** add `agents: Option<&'a AgentScope<'a>>` to `ReviewView`, set from `Context.agents` in the handler's `view()`, and pass it from `diff_row`/`submitted_side` into `editor()` as `Rows.agents`. The scope is the one the entity rows already use, so a proposed and a published id both resolve.
- **DEV-8174:** drop `required` from the note `textarea`, so neither the browser nor Datastar blocks "Not now". No `aria-required` either: `docs/src/editor/rendering.md` says no input carries `required` or `aria-required`, and the note's hint ("The depositor reads this on their own form. It is required."), already referenced by `aria-describedby="note-hint"`, tells a screen-reader user the same. The server already refuses an empty or whitespace-only note on the confirming post (`NOTE_REQUIRED`, `handlers/review.rs:80`, `finish` re-renders the prompt with the reason), covered by `a_reject_with_no_note_is_refused` and `a_request_changes_with_no_note_is_refused`. "Not now" stays a plain save, so a typed note survives backing out (`a_note_survives_backing_out_of_the_confirmation`). No Mosaic change.
- **DEV-8173:** wire the row controls (roadmap recommendation, confirmed as the run's decision).
  - `#review-form` posts `datastar::post(&action).submitter_first().form()`, as the section and entity forms do.
  - `editor()` takes the view as well as the row (`editor(view, row)`, called from `submitted_side`, which gains the view too) and passes `Rows.action = "/review/{shortcode}/fields"`, plus `Rows.posted`, `Rows.submitted` (equal to `posted`) and `Rows.adding` from the view, so a blank added row survives the re-render exactly as on the section form (`widgets::row_keys`). `posted` and `adding` are set by the row action's answer only: a plain save, a prompt and a `GET` render from what is stored, as the section form's explicit save drops posted rows.
  - Two routes in `web/src/routes.rs`, declared right after `/review/{shortcode}`: `POST /review/{shortcode}/fields/{field}/add` and `POST /review/{shortcode}/fields/{field}/{key}/remove`, handlers `review::add_row` / `review::remove_row`, each taking `Rdu`, `Enhanced` and `Form<Vec<(String, String)>>`. POST-only like the section and entity row routes (`docs/src/editor/routing.md` "The two row paths are the one exception").
  - A shared `row_action` in `handlers/review.rs`: remove drops the row key with `FormBody::pairs_without_row` before anything is read; the field must be one of `context.rows` that is changed and has a registry shape with `Shape::has_rows`, else the 404 page, mirroring `sections::row_action`'s `unknown_field`. It then runs the same path as a save (entity decisions, `decisions()`, working note, claim, `SubmissionRepository::update`, the same refusals, the filter read from the posted `show` pair exactly as `act` reads it), and answers with the region rendered with the posted body kept and, for add, one blank row on that field. A posted Revert on the acted field is not refused: the editor is still on screen when the reviewer flips the radio without saving, so the action saves the Revert (which `decisions()` stores with no substitute) and the field re-renders read-only.
  - The save path in `act` is extracted into one function both `act` and `row_action` call, so a row action cannot drift from a save (one writer of `review_state`).
  - **A default save button first in `#review-form`.** Implicit submission (Enter in a text input) presses the form's first submit button in tree order (the Mosaic combobox's `KEYDOWN` comment says the same). Today every submit on the review form posts the fixed URL, so Enter saves; once `formaction` is honoured, Enter in the in-place Name input would press the first row control on the page, e.g. remove the first alternative name. The form therefore starts with a visually hidden submit carrying `intent=save` (`sr-only`, `tabindex="-1"`, `aria-hidden="true"`), so Enter keeps saving.

## Alternative Approaches Considered

- **DEV-8174, `formnovalidate` on "Not now"** (issue and roadmap first choice): rejected; Datastar 1.0.2's form fetch calls `checkValidity()` on the form whatever the submitter says, verified in the vendored bundle. It would also need a new Mosaic button method for nothing.
- **DEV-8174, "Not now" as `type="button"` that navigates (`GET /review/{shortcode}`)**: rejected; it throws away a typed note, which the current "Not now posts a save" design exists to keep.
- **DEV-8174, `novalidate` on `#review-form`**: rejected; it also switches off constraint validation of the in-place editors' own controls (date inputs) on every save.
- **DEV-8173, stop rendering the row controls** (cheapest shape): rejected by the roadmap's decision; a reviewer who can edit a list in place must be able to drop a wrong row, and leaving inert controls is the bug.
- **DEV-8173, a row `intent` on `POST /review/{shortcode}`** (the issue's second option): rejected; the tile emits `formaction` controls for every row shape, so an intent would need a second rendering of every row control, while `submitter_first()` plus two routes is the pattern the section and entity forms already use.

## Technical Considerations

- `Context.agents` is built from all this submission's `Submitted` proposals, including one the reviewer is about to reject; that is correct for display (the reviewer must see who a row names) and is not the approve gate's scope.
- `Rows.search_path` and `Rows.vocabulary_path` stay `None` and `Rows.propose` stays `false` on the review page; `the_review_editor_offers_a_stored_snsf_discipline_as_a_select` pins that.
- A row action is a save: it stores every decision and the working note in the body and claims the submission, last write wins, exactly as "Save review decisions" does; a submission gone since the page loaded gets `SAVE_REFUSED_GONE`, a storage error `SAVE_REFUSED_STORAGE`. Documented in `docs/src/editor/review.md`.
- A row action while a confirmation prompt is open carries `confirmed=1` but no `intent`, so it saves (keeping the typed note) and the answer renders without the prompt; it never ends the round. Accepted: the reviewer opens the prompt again with the note still there.
- Removing the last row of a field stores a cleared substitute (`Value::Null`), as clearing a scalar does; Add then Remove back to the submitted rows stores no substitute, because `substitute()` compares the result with the submitted value. A half-filled added row (text with no language, a partial grant) is stored by a row action exactly as by a save today; the approve gates refuse what does not convert.
- The review save path has no `over_cap` guard (the section form's `MAX_VALUES_PER_FIELD` refusal); the row action does not add one, since a plain save already accepts the same body and the routes are RDU-only.
- Focus after Add follows the tile's existing rule (`is_added_row`, driven by `Rows.adding`), as on the section form. Focus after Remove, and after "Not now" closes the prompt, falls to the document on both forms today (the removed button leaves the DOM; `pages/review.rs` sets no `autofocus`). This PR keeps the section form's behaviour and does not fix it; a follow-up for both forms goes on the run's end-of-run list.
- Row controls that work once `Rows.action` is set: every `repeatable_list` row's Add and Remove (multilingual, string, reference and publication rows; funding's grant-row Remove; the row-level Remove of `attributions` and `contactPoint`, which render no Add). Add on `funding` appends a grant whose funder cannot be chosen on the review page (its search is inert, below); accepted, and listed with the out-of-scope controls.
- Out of scope, still falling through to a save or inert: completing a funding grant added on the review page, the `intent` controls inside a row (role chip "Remove role", agent "Change", "Add another funder" inside a grant) and the agent search that appends to `attributions` and `contactPoint`, inert on the review page because `Rows.search_path` is `None`. The issue names row Add and Remove only; a follow-up issue is proposed on the run's end-of-run list.
- A plain (non-Datastar) post to a row URL is redirected to `/review/{shortcode}` without the `?show=all` query, since the filter travels in the body; acceptable for a request only a script sends.
- New URLs are labelled by `page_url` without edits (routes from `route_paths()`); `Enhanced` redirects a plain post to `/review/{shortcode}` because `page_of` cuts at `/fields/`.
- No schema, migration or public API change. No ADR names these issues (grep of `areas/deposit/docs/adr`, `docs/adr`).
- Design context: no Claude Design artifact; these are behaviour fixes that add no new visual element, so none is needed.

### Accessibility

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|-----------------|-------------------------|---------------|---------------------|--------------|---------------|
| Note textarea in the Request changes / Reject prompt | existing hand-written `field-input field-textarea` markup (not Mosaic's `textarea()` builder; unchanged by this PR) | unchanged; Tab reaches it, then "Yes, …", then "Not now" | label "Why this is being rejected" / "What the depositor needs to change"; `required` removed; `aria-describedby="note-hint"` (whose text says "It is required.") unchanged | enabled | the server's refusal renders in `status()`, the page's `aria-live="polite"` region, as today |
| "Not now" | Mosaic `button` (Secondary, submit) | unchanged | name "Not now" | enabled; now actually operable with an empty note | the prompt disappears; the region re-renders |
| Row Add / Remove in the review in-place editor | the same `widgets` tile controls the section form renders | unchanged order; focus after Add moves to the added row (`is_added_row`); after Remove it falls to the document, as on the section form (known gap, follow-up) | names unchanged ("Add …", "Remove <noun> N") | enabled | the region re-renders with the "Review decisions saved." notice a save renders |
| Default save submit (new, first in `#review-form`) | plain `button type="submit"` | not focusable (`tabindex="-1"`), reached only by Enter's implicit submission | `aria-hidden="true"`, visually hidden | hidden from AT and keyboard; the visible "Save review decisions" stays the control a user operates | as a save |
| Agent ids in the review in-place editor | `widgets` agent card | unchanged | the resolved person or organisation name replaces the id and the unresolved message | read-only display as today | none |

Contrast and reflow: no colour or layout change.

Deviation recorded: the note prompt keeps its hand-written textarea rather than Mosaic's `textarea()` builder (whose only obligation method is `.required()`, the attribute this fix removes); moving it is not needed for the fix. The refusal is not associated with the textarea (`aria-invalid`, `aria-describedby`): pre-existing, unchanged here.

## Implementation Phases

#### Phase 1: Contributors and funders show names on the review page (DEV-8511)

- [x] Add `agents: Option<&'a AgentScope<'a>>` to `ReviewView` (`web/src/pages/review.rs`) and set it in the handler's `view()` (`web/src/handlers/review.rs`) from `Context.agents`; update the page tests' `view()` fixture
- [x] Change `submitted_side(row)` and `editor(row)` to take the view (`submitted_side(view, row)`, `editor(view, row)`), set `Rows.agents` from it, and update the direct caller in `the_review_editor_offers_a_stored_snsf_discipline_as_a_select`; rewrite the comment above `Rows` in `editor()` to say what is passed
- [x] Handler test in `handlers/review.rs`: a submission (`a_submission`) whose `attributions` names a proposed person (`a_person_proposal`, rows shaped `{"contributor": "<id>", "contributorType": ["Author"]}`) and a published person (`person-001`, "Philippe Gonzalez" in the corpus) renders both names in `GET /review/{shortcode}` and not the text "No person or organisation with this id" (`UNRESOLVED_AGENT` is private to `widgets.rs`, so assert the literal); fails on the unfixed code
- [x] Handler test: a `funding` grant whose funder is a published organisation (e.g. `organization-002`; read its name from `areas/access/dpe/server/data/organizations/`) renders the organisation's name, not the unresolved text
- [x] Update `docs/src/editor/review.md` ("The in-place editor *is* the depositor's control") to say the editor resolves agent ids through the review's scope, proposals included
- [x] Run `bazel test //areas/deposit/editor/web:editor_web_test`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: "Not now" closes the note prompt while the note is empty (DEV-8174)

- [x] In `confirm_note` (`web/src/pages/review.rs`), remove `required` from the note `textarea`; rewrite the doc comment on `confirm_note` ("`required` on the control and enforced on the server") to say the note is enforced on the server only, and why (Datastar 1.0.2's form fetch runs `checkValidity()` itself and ignores `formnovalidate`, so a `required` note blocks "Not now"); update the "Not now" comment on `confirm_buttons` if it needs it
- [x] Rendering test in `pages/review.rs`: the Reject and Request changes prompts render a `<textarea` tag that carries no `required` attribute (assert on the tag itself, not the page: the hint text "It is required." contains the word)
- [x] Commit `web-e2e-tests/tests/review-not-now.spec.ts` and the `0820` entry with `NOT_NOW_SHORTCODE` in `web-e2e-tests/playwright.config.ts` (already in the working tree); the spec presses "Not now" on both prompts with an empty note and asserts its own `POST /review/0820` and the prompt gone
- [x] `just test-e2e-editor`: `review-not-now.spec.ts` passes (the run defers E2E to its final gate)
- [ ] `eng:test-browser` keyboard pass on the Reject prompt: Tab to "Not now", Enter closes the prompt with an empty note (the run defers browser checks to its final gate)
- [x] Update `docs/src/editor/review.md` "Ending a review round" (or the confirmation paragraph) to say the note is required by the server, not the browser, and why
- [x] Run `bazel test //areas/deposit/editor/web:editor_web_test`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: Add and Remove in the review's in-place editor change the row count (DEV-8173)

- [x] `diff_form` posts `datastar::post(&action).submitter_first().form()`; rewrite its comment (`pages/review.rs` "No __prevent: …"); update `the_enhanced_path_posts_the_form_body_rather_than_signals` to the `evt.submitter?.formAction || '/review/0801d'` form and the comment in `accept_all_is_a_named_submit_on_the_same_form` that says a formaction would be ignored
- [x] Render the default save submit (`intent=save`, visually hidden, `tabindex="-1"`, `aria-hidden="true"`) as the first submit in `#review-form`, with a comment naming implicit submission; rendering test: the first `type="submit"` inside `#review-form` carries `value="save"`
- [x] Add `posted: Option<&'a FormBody>` and `adding: Option<&'a str>` to `ReviewView` (and to the page tests' `view()` fixture); `editor()` sets `Rows.action` to `/review/{shortcode}/fields`, `Rows.posted`, `Rows.submitted` (= `posted`) and `Rows.adding`; replace the "no add/remove action" comment
- [x] Extract the save branch of `review::act` into one function that both `act` and the row action call
- [x] `review::add_row` and `review::remove_row` (`Rdu`, `Enhanced`, `Form`) sharing a `row_action`: remove applies `FormBody::pairs_without_row` before anything is read; a field that is not a changed, row-shaped row answers the 404 page (a posted Revert is stored, not refused); otherwise save as a plain save does and answer the region with the posted body kept and, for add, one blank row
- [x] Declare `/review/{shortcode}/fields/{field}/add` and `/review/{shortcode}/fields/{field}/{key}/remove` in `web/src/routes.rs` after `/review/{shortcode}`, with a comment saying why they mirror the section's row routes
- [x] Add both templates to `DATASTAR_WRITES` in `handlers/mod.rs::every_datastar_write_refuses_a_plain_post_and_stores_nothing` (the array becomes `[&str; 9]`, add then remove, right after `/review/{shortcode}`, in `routes()` order); the handlers take `Enhanced` before `Form` so the plain post is redirected before any field check
- [x] Handler tests use `a_submission` with an `alternativeNames` change of at least two rows (and an `attributions` change for the agent-row test), so the field is a changed row of the diff
- [x] Handler test: a remove on a changed `alternativeNames` row stores a substitute without that row, keeps a decision posted with it, and the re-rendered region has one row fewer
- [x] Handler test: an add re-renders the region with one more row for that field and stores nothing new for the blank row
- [x] Handler test: a row action on an unchanged field and on a field that is not row-shaped answers 404 and stores nothing
- [x] Handler test: a remove on a field whose posted decision is Revert stores the Revert with no substitute
- [x] Handler test: an add with `show=all` in the body re-renders the unchanged rows too
- [x] Handler test: a save after an add re-renders without the blank row (posted rows are kept by a row action only)
- [x] Handler test: a remove of an `attributions` row stores a substitute without it (the agent-row Remove is a row control too)
- [x] Append `0826` to `DEPOSITOR_SHORTCODES` and export `REVIEW_ROWS_SHORTCODE = DEPOSITOR_SHORTCODES[34]` in `web-e2e-tests/playwright.config.ts`, and commit `web-e2e-tests/tests/review-row-controls.spec.ts` (already in the working tree); the spec adds a row, fills and saves it, reloads and asserts the stored count, then removes a row, reloads and asserts the stored count
- [x] Add to that spec: Enter in the in-place Name input saves and leaves the `alternativeNames` row count unchanged (the default-submit guard)
- [x] Re-accept the review snapshots whose `#review-form` markup changes (`web/src/pages/snapshots/editor_web__pages__review__tests__review_diff.snap`, `…review_diff_unpublished.snap`, `…review_diff_saved.snap`) with `just snap-accept //areas/deposit/editor/web:editor_web_test`; review the diff: only the `data-on:submit` string, the default submit and row-control `formaction`s may change
- [x] Update `docs/src/editor/review.md`: the "intent rides on the submit button" bullet (formaction is now posted, for row controls only), "No new routes" in "Ending a review round" (the row routes are the exception, as on the section form), and that a row action saves and claims like "Save review decisions"
- [x] Update `docs/src/editor/routing.md`: two rows in the route table and the POST-only exception paragraph covering the review row paths
- [x] Grep `docs/src/editor/` and `areas/deposit/editor/CLAUDE.md` for statements that the review form posts one fixed URL or ignores `formaction`, and correct each
- [x] Run `bazel test //areas/deposit/editor/web:editor_web_test`; it passes
- [x] `just test-e2e-editor`: the whole suite passes, both new specs included (the run defers E2E to its final gate)
- [x] Run `just check && just test`; it passes (the run's final gate)
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Acceptance Criteria

- [x] On the review page, a contributor naming a proposed person shows that person's name, and one naming a published person shows the published name; no row shows "No person or organisation with this id" for an id the scope resolves (DEV-8511)
- [x] A funder naming a published organisation shows the organisation's name (DEV-8511)
- [x] "Not now" closes the Request changes and Reject prompts with the note empty, and with a typed note keeps the note for the next prompt (DEV-8174)
- [x] Confirming Request changes or Reject with an empty or whitespace-only note is still refused with the note-required message (DEV-8174)
- [x] Add appends an empty row and Remove drops that row in the review's in-place editor; a filled added row and a removal are stored and survive a reload (DEV-8173)
- [x] A plain (non-Datastar) post to either row URL stores nothing and is redirected to `/review/{shortcode}` (DEV-8173)
- [x] The two E2E specs pass under `just test-e2e-editor`, which they failed on unfixed `origin/main`
- [ ] Keyboard-only: on the Reject prompt with an empty note, Tab to "Not now" and press Enter closes the prompt, verifiable with `eng:test-browser` Phase 5.1
- [x] Enter in an in-place text input on the review page saves and removes or adds no row (DEV-8173)
- [x] `just check && just test` passes

## Dependencies & Risks

- `docs/specs/2026-11-09-editor-visual-pass/01-test-editor-behaviour-lockdown-plan.md` describes the note as a `required` textarea that never posts empty; that was a description of then-current behaviour for a test plan, not a decision with a rationale, so this is no reversal. Its whitespace-only refusal test stays valid.
- Removing `required` drops the browser's inline "Please fill out this field" on "Yes, reject"; the server's refusal replaces it, already worded and tested.
- `submitter_first()` changes what every submit on `#review-form` posts to: a submitter without a `formaction` falls back to the form URL (`evt.submitter?.formAction` is the form's own action for a plain submit button), so Save, Accept all, Approve and the prompts keep posting `/review/{shortcode}`.
- The E2E project codes `0820` and `0826` are appended to `DEPOSITOR_SHORTCODES` (the config's own rule); their names pass the vocabulary check.
- Later roadmap phases (2, 3, 5) edit `pages/review.rs`; this PR lands first.

## Success Metrics

- Reproduction baseline on unfixed `origin/main`: `review-not-now.spec.ts` "Not now closes Reject's prompt" times out with no `POST`; `review-row-controls.spec.ts` "Add appends a row" receives 2 rows where 3 are expected. After the fix both specs pass.

## References

- Roadmap: `.claude/tmp/rdu-review-one-pass-roadmap.md` (local, not committed), Phase 1
- Section row actions: `web/src/handlers/sections.rs:1100-1238`, `web/src/pages/section.rs:985`
- Entity form submit: `web/src/entity/mod.rs:633`
- `FormBody::pairs_without_row`: `core/src/form.rs:100`; `editor_core::review::decisions`: `core/src/review.rs:337`
- Datastar form-mode validation: `areas/deposit/editor/public/vendor/datastar.js` (v1.0.2)
- `areas/deposit/editor/CLAUDE.md` "A row control is a submit button carrying `formaction`"
- Institutional learnings: none apply (searched `docs/learnings/` and dasch-specs `learnings/`)
