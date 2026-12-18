---
title: "feat(editor): review a submission in one pass, and show the depositor what to fix"
type: feat
date: 2026-12-14
author: "Marcin Procyk"
status: implemented
repository: dsp-repository
linear_project: rdu-reviews-a-submission-in-one-pass-and-the-depositor-fixes-it-in-one-5afbfaa957a0
---

# feat(editor): review a submission in one pass, and show the depositor what to fix

## Overview

The review round model for the metadata editor: which decisions a reviewer can set on a project field, how a decision is saved, where a reviewer's note for one field lives, what a request for changes hands back, and what carries from one round to the next. It covers six issues of the Linear project "RDU reviews a submission in one pass, and the depositor fixes it in one round" (P-DEV-434): DEV-8512, DEV-8515, DEV-8519, DEV-8525, DEV-8517 (with its comment about lost reviewer edits) and DEV-8518. They are Phases 3 to 5 of the project roadmap; this plan splits them into six phases.

All paths are under `areas/deposit/editor/` unless they start at the repository root. Code references are to `feature/dev-8513-review-values-as-text` at `7c941b82` (PR #718, stacked on #710), by function name.

## Problem Statement / Motivation

The first real reviews (0831, 0871) and the stage tests (0810, 1111) show the same pattern: a reviewer cannot tell what they have decided, a depositor cannot tell what to fix, and the second round starts from zero.

- The segmented decision control reads as two buttons, not as a state (DEV-8512). A changed decision is saved only by a mid-page "Save review decisions" button, and nothing shows an unsaved change (DEV-8515).
- "Not reviewed yet" silently means "please fix": request-changes sends back every field that is not accepted, and the depositor sees no list of those fields (DEV-8517).
- Feedback is one note for the whole project, shown in the narrow sidebar box (DEV-8525).
- A reviewer's in-place edit is dropped on "Request changes": `returned_draft` (`web/src/handlers/review.rs`) returns the depositor's submitted payload (DEV-8517 comment).
- After a resubmission, every field needs review again, although the depositor was told accepted fields are "submitted unchanged" (DEV-8519).
- "Accepted, fixed" reads as "corrected", and a field the depositor changed looks like every other (DEV-8518).

## Proposed Solution

Decisions taken with the owner in planning, each with the reason it holds:

1. **Autosave posts the whole form, as the section form already does.** A change on the review form (a decision, an in-place value, a field note) posts the form after a 1 s debounce, with no `intent`, which the handler reads as `save`. The expression is the section form's (`web/src/pages/section.rs`: `"data-on:change__debounce.1s"`, guarded by `AUTOSAVE_NOT_COMBOBOX`), with a second guard so nothing inside the finish panel autosaves. "Save review decisions" goes away; the row badge and the summary come back from the server. The one-form, one-body, one-transaction rule in `docs/src/editor/review.md` ("The diff is one form, not one request per field") still holds, and no route is added.
2. **A new decision, "Needs change", for project fields** beside Accept and Revert. Revert keeps the published value; Needs change sends the field back to the depositor. Project fields get no "Reject": on an unpublished project there is nothing to reject *to*, and Needs change is what a reviewer means. This answers DEV-8512's open question.
3. **Request changes is refused while any changed field is undecided**, as Approve already is. "Accept all remaining" clears it in one click and never touches a Needs change field. Every field a round returns is therefore Accepted, Reverted or Needs change, never "Not reviewed yet" by accident.
4. **A note per field, inside `FieldReview`** (`core/src/review.rs`), so it lives in `submissions.review_state` and is snapshotted into `review_rounds.review_state` with no migration. Request changes requires the general note unless at least one field is Needs change and every Needs change field carries its own note. Reject keeps the general note required. Approve still needs none.
5. **The returned draft keeps RDU's substitutions.** Request changes hands back the submitted draft with every substitution of an accepted or sent-back field applied (`review::returned`, one core function). A reverted field keeps the depositor's value, as today: they still have it to rework.
6. **The round records what was submitted.** A new nullable `review_rounds.submitted_payload` column (migration `0002`) holds the submission's payload, written by every outcome in the transaction that ends the round. With the round's `review_state` snapshot it gives the returned draft (`review::returned`), and it keeps the depositor's original value for every field RDU substituted.
7. **Carry-over at submit.** The new submission's `review_state` is seeded with the Accept decisions of the project's newest round that is not a withdrawal, when that round asked for changes and recorded a submitted payload, for each field whose resubmitted value equals the value the round returned. Only the decision is copied, never a substitute or a note. Rounds from before the migration carry nothing over, as today.
8. **The depositor's returned draft names each field's state**: "Accepted" (locked until the next round), "Please fix" with the reviewer's note, "Changed" on a field the round reviewed once the depositor's value differs from the value the round returned (revised at the final review, 2026-12-18: not on fields the round did not review), "RDU kept the published value" on a reverted field, and "Changed by RDU" on a substituted one, with the depositor's own value in the round box. The rail marks a section holding a "Please fix" field that is not yet changed, and the round box lists those fields as links.

Out of scope:

- **Proposed people and organisations** keep their own Accept / Reject decisions (`entity_proposals.decision`), are not carried over, and get no notes. Request-changes moves them back to Draft as today.
- **The mail to the depositor** (DEV-8516) is Planning B and reads this model.
- **DEV-8517's "small extra"** (the banner speaks of "the depositor" in the third person): no change. That sentence is the RDU-audience wording in `round_wording` (`web/src/pages/section.rs`); a depositor already reads "…until you submit it again; everything else is yours to edit". The report was made from an RDU account.

## Alternative Approaches Considered

- **One post per decision control, to a new per-field route.** Smaller requests, but it reverses the documented one-form decision, and in-place value edits and notes would need a second write path. Rejected.
- **A revision token in the form, answering 409 when stale.** Two reviewers on one submission are last-write-wins by design (`review.md`, "Concurrent review is visible, not locked"). Rejected: it guards a case the take-over banner already makes visible.
- **Relying on the page to post every decided row.** Today `review::decisions` rebuilds the whole `ReviewState` from the posted body, so a row the page does not render posts nothing and its stored decision is erased by the next autosave; keeping carried Accepts alive would then depend on where the page draws them. Instead `decisions` keeps the stored `FieldReview` of a changed row whose decision key is absent from the body (a rendered decision control always posts its key, "Not reviewed yet" as an empty value), so persistence does not depend on rendering. Carried rows still sit in a closed `<details>`, now as a presentation choice.
- **Recording the returned draft instead of the submitted payload.** It is the same column, but the depositor's original value of a substituted field would then survive nowhere: the submission row is deleted with the round, and today that original survives only because the returned draft holds it. Rejected for `submitted_payload`, from which the returned draft is derived.
- **Returning a reverted field with the published value** (the approved record's rule, `decided_draft`). It would discard the depositor's rewrite, which `review.md` keeps on purpose ("its submitted value was discarded, so the depositor has nothing to preserve and every reason to try again"). Rejected; the field says RDU kept the published value instead.
- **No stored payload** (carry every Accept and rely on the accepted-field lock). Cheapest, but nothing would know what the depositor got back, so DEV-8518's "Changed" state could not be computed and an accepted substitute would carry over against the depositor's original value. Rejected for the one-column migration.
- **Notes in a new table keyed by round and field.** `review_state` is already keyed by field and already snapshotted per round. Rejected: a migration for nothing the JSON does not already give.
- **A `carried` flag on `FieldReview`** so carried rows stay grouped after a decision change. Membership is computed from the round and the submitted payload, which do not change during a review, so it needs no stored flag.
- **Changing Mosaic's `Secondary` button style** so "Request changes" no longer looks disabled (DEV-8512 comment). That would restyle the variant on DPE too. The review page uses `Outline` for "Request changes" and "Accept all remaining" instead, a call-site choice; whether `Secondary` reads as disabled elsewhere is a Mosaic question for another issue.

## Technical Considerations

- **Rationale this plan changes.** `returned_draft`'s doc comment says the depositor "resumes from what they sent, which is what the note and the per-field decisions are about". That held while a substitution was only shown, never applied. Daniela's report on DEV-8517 (0871, a stable GeoNames link replaced in review and lost on "Request changes") shows a reviewer's edit has to survive the return; the depositor's own value stays readable from `submitted_payload`. No ADR or PRD decision is reversed: REQ-4.5 of the editor v1 PRD asks only that the per-field state and the note be retained.
- **Single writer of `review_state`.** Today only the review handler writes it. Carry-over adds `sections::submit` as the writer of a new row's *initial* value, through the pure core function `review::carried_over`. The submit path stays the only creator of a production submission (the `Submission { .. }` literals in `web/src/handlers/projects.rs` are test fixtures).
- **One definition of the returned draft.** `review::returned(submitted, state)` is used by `returned_draft` when writing the draft, by `carried_over`, and by the depositor's "Changed" comparison. A `Some(Null)` substitute removes the member, as in `decided_draft`.
- **The accepted-field lock is unchanged**: it reads the newest round's Accept decisions, only while that round asked for changes (`handlers/sections.rs`, `context`). Because the returned draft holds RDU's substitutes, a locked accepted field holds the value RDU accepted, so carry-over's equality check holds by construction. Carry-over looks past a withdrawal and the lock does not; the equality check is what makes that safe, since a field edited after the withdrawal does not carry.
- **Stored JSON stays readable.** `FieldReview.note` is `#[serde(default, skip_serializing_if = "Option::is_none")]`, so old states and snapshots parse. A rolled-back build that meets `"needs_change"` falls into `ReviewState::parse`'s fallback (an empty state and an error for the log).
- **Name collisions.** Field notes post under `field-note.{field}`, a constant in `editor_core::review` beside `DECISION_PREFIX`. No registry id starts with `field-note.`, and the general note keeps its name `note`.
- **Autosave and the finish panel.** An intent-less post re-renders with the confirm prompt gone, and Datastar's form mode refuses to post while a `required` control is empty (`checkValidity` in the vendored bundle). So: the change expression ignores events from inside the finish panel; the note textareas lose `required` (the server already refuses an empty note with `NOTE_REQUIRED`) and carry `aria-required` where the note is required; and a save that carries the open prompt's intent in a hidden field re-renders that prompt.
- **Enter in an in-place text input** submits the form through its first submit button in tree order. #710 already put a visually hidden, `aria-hidden` "Save review decisions" (`intent=save`) first in `#review-form` for this reason, because row Add/Remove buttons carry a `formaction`. It stays, and is rendered whenever the form has an in-place editor; only the visible "Save review decisions" goes away. Enter then does what an autosave does, and never reaches "Accept all remaining" or a row control.
- **Browser validation blocks autosave.** The vendored Datastar 1.0.2 runs `checkValidity()` on the whole form before a form fetch unless `form.noValidate` is set. #710 already dropped `required` from the confirm prompts' note (the server answers `NOTE_REQUIRED`), but an invalid value in a closed "Edit" (the year's `pattern`) still refuses every post, and with autosave that failure is silent on every change. DEV-8586 makes the refusal visible: `#review-form` opens the closed "Edit" of an invalid control on `invalid`, so the browser shows its message there; the form stays validated (`novalidate` would post a half-typed `type="date"` as empty). It must merge before this plan's Phase 2, and Phase 2's autosave inherits it: a refused autosave opens that Edit and focuses the value.
- **Autosave and row Add/Remove.** A row's Add or Remove posts the whole form to its own `formaction` (`/review/{shortcode}/fields`, `submitter_first`). Typing in a row and then pressing Remove fires `change` too, so a debounced autosave follows the Remove. If it reads the form before the Remove's response has morphed the page, it posts the old rows and the removed row comes back. The autosave expression therefore skips while a Datastar fetch from the form is in flight, and an E2E test pins it.
- **Morph and client state.** Datastar's morph removes attributes the new markup lacks, so a `<details>` the reviewer opened closes on the next autosave unless it carries `data-preserve-attr="open"`. Every new `<details>` follows `edit_disclosure`'s rule from #718: a server-forced `open` is never preserved (or the server could not close it again), and otherwise the reader's open state is. An input keeps its live value when its `value` attribute is unchanged (learned in DEV-7683, `docs/specs/2026-11-03-editor-stage-triage/02-fix-editor-pre-prod-polish-plan.md`). Text typed into another field while an autosave is in flight can be overwritten by the response; the section form has the same trade-off and documents it (`docs/src/editor/project-form.md`, "Autosave, and the sign-out warning").
- **A late autosave after the round ended** finds no submission row. It answers like any other post against a finished round and never recreates the row.
- **Cost per autosave.** The review `context` gains one indexed read of the project's newest rounds and one JSON parse. A failure there degrades to "no carried rows" with a log line, never a storage-error page.
- **Key space.** `accepted_fields` and `review_state` are keyed by `ProjectRaw` member names; `mode_of` receives registry ids, one of them dotted (`accessRights.embargoDate`). `mode_of` compares the two exactly, so today an accepted `accessRights` leaves the `accessRights.embargoDate` control editable on the page. The per-field review value the section page reads maps a registry id to its member by the id's first segment, the rule `ProjectDraft::get` already follows for a dotted id (`core/src/draft.rs`).
- **Security.** Notes are free text rendered by Maud (escaped). The new form names are read only for changed rows, under the same rule as decisions (`review.md`, "Only fields the submission actually changes are read back").
- **Snapshots.** `web/src/pages/snapshots/editor_web__pages__review__tests__review_diff*.snap` churn by design. Accept them with `cargo insta accept`, never by renaming `.snap.new` (`docs/learnings/test-setup/insta-snapshot-accept-by-rename-keeps-assertion-line.md`).
- **Branch base.** Roadmap Phases 1 and 2 (#710, #718) and their follow-ups DEV-8586 and DEV-8587 change `web/src/pages/review.rs` first. This plan's commit sits on #718's branch. Execution starts once DEV-8586 has merged (Phase 2 depends on it) and branches from `origin/main` then; a PR still open at that point is stacked on (`gh pr create --base <branch>`), per `docs/src/git-conventions.md`.
- **Design context.** No Claude Design output was captured, by the owner's choice: every control is an existing Mosaic tile and the wording comes from the issues. **Design prerequisite:** UI design context was not finalized before planning. Implementation may need revision after Claude Design output is captured.

### Accessibility

Design system: Mosaic (`modules/mosaic/tiles`). Every control below uses a tile; the one tile change is the segmented radio group's checked mark, made on the tile so the entity decision control gets it too.

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|-----------------|-------------------------|---------------|---------------------|--------------|---------------|
| Field decision (Accept / Revert / Needs change / Not reviewed yet) | `radio_group(..).segmented().legend_hidden()` | Tab into the group, arrows between options (the 1 s debounce means arrowing through saves only the option left checked); focus stays on the checked radio after the morph (stable ids) | Native radios; legend "`<field>` — decision"; checked state from `:checked`, shown by a decorative check glyph (`content: "✓" / ""`) and the decision's colour, never by colour alone | Revert absent (not disabled) where nothing is published, as today | None; the row badge is visible text |
| Autosave status | Text beside the summary, outside the live region | Not focusable | Plain text "Saved at HH:MM UTC" | Rendered once the submission has been saved | Success is not announced (it would speak on every arrow key). A refused save writes the existing `Warning` notice into the existing polite region |
| Field note | Native `<details data-preserve-attr="open">` + Mosaic textarea | Summary in row order, after the decision | Summary "Note for the depositor"; textarea label "Note for the depositor, `<field>`" | Forced open while the decision is Needs change and no note is written yet; a written note renders open on load; otherwise a reviewer's own open state survives autosaves (revised at the final review, 2026-12-18) | None |
| Carried-over rows | Native `<details data-preserve-attr="open">` | One summary after the changed rows | Summary "Accepted in the previous round (N)" | Closed by default; opened by the server while a row in it needs the reviewer (revised at the final review, 2026-12-18) | None |
| Finish buttons and prompts | Mosaic `button`: Approve `Primary`, Request changes and Accept all remaining `Outline`, Reject `Outline`; note textarea | Unchanged order; visible focus ring on `Outline` | Text labels; note textarea `aria-required="true"` where the note is required, no `required` attribute | Enabled; refusals answer in the confirm region | Refusal text in the existing notice |
| Depositor field states | Mosaic `badge(..).status()` + one review note element per field | Unchanged | An element `{field id}-review` holding the state word first ("Please fix: …", "Changed by RDU") and the note; every editable control adds it to its `aria-describedby`. Accepted stays plain text read in browse mode, as today, with no describedby | Accepted: plain text, as today; Please fix: editable | None; "Changed" appears after an autosave without an announcement |
| Rail mark | `rail_glyph` / `rail_link_label` | Unchanged | The link's `aria-label` becomes "`<title>`, N of M required, N fields to fix" (visible title first); the glyph is `aria-hidden` and differs in character and shape from "!" and "✓"; "fields to fix" takes precedence over "!"; the link also shows a visible "N fields to fix" line (revised at the final review, 2026-12-18) | Shown only while the form is editable | None |
| Round box field list | Mosaic `alert` with a list of links | Links in reading order | List named "Fields to fix"; link text is the field label; each item says "Changed" once changed; a field with no control on its page is plain text, not a link | Shown only while the form is editable | Not live (outside the status region, as today) |

- **Contrast:** the checked segment's text and glyph against each decision colour in `style/main.css` (Accept, Revert, Needs change, Not reviewed yet), with the Needs change stop chosen so text reaches 4.5:1; the `Warning` badge for "Please fix" (`warning-700` on `warning-50`); the rail mark. In forced colours the checked segment is `Highlight`/`HighlightText` for every decision and the glyph inherits `HighlightText`, so decisions differ by text only.
- **Reflow:** at 320px and 400% zoom the four-option segmented control wraps onto a second line and never scrolls horizontally (`web-e2e-tests/tests/viewport.spec.ts`). Fragment links from the round box land below the sticky status region (`scroll-mt`).

## Implementation Phases

Reviewers for every phase review, from `eng.yaml` plus this change: `eng:review:reference-reviewer`, `eng:review:security-reviewer`, `eng:review:accessibility-reviewer`, `eng:review:ivan-reviewer`, `eng:review:maud-datastar-reviewer`, `eng:review:rust-reviewer`, `eng:review:design-reviewer`, and `dune:dune-reviewer` (Phases 4 and 5 change what a round records).

#### Phase 1: The decision controls read as a state

DEV-8512 (first part and comment). Files: `modules/mosaic/tiles/src/components/form/radio_group/`, `modules/mosaic/tiles/src/components/form/choice.css`, `modules/mosaic/playground/src/showcase/radio_group.rs`, `web/src/pages/review.rs`.

- [x] Mosaic segmented radio group: the checked option shows a check glyph before its label, decorative (`content: "✓"` then `content: "✓" / ""`), inheriting `HighlightText` in forced colours
- [x] Tile test: the checked segment carries the glyph rule and the accessible name of the radio is its label alone
- [x] Playground showcase for the segmented radio group shows the checked mark
- [x] "Request changes" and "Accept all remaining" use `ButtonVariant::Outline`
- [x] Run `just check && just test`; both pass
- [x] Run `just test-a11y-editor`; it passes
- [x] Run `eng:test-browser` on `/review/{shortcode}`; no defect reported
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: Decisions save when they change

DEV-8515. Files: `web/src/pages/review.rs`, `web/src/handlers/review.rs`, `web-e2e-tests/tests/`, `docs/src/editor/review.md`.

- [x] Review form: `"data-on:change__debounce.1s"` on `#review-form`, posting `datastar::post(&action).form()`, guarded by `AUTOSAVE_NOT_COMBOBOX` (moved where both pages can use it), by a guard that ignores events from inside the finish panel, and by a guard that skips while a fetch from the form is in flight
- [x] Remove the visible "Save review decisions" button; keep "Accept all remaining" and the hidden first-submit save (#710), rendered whenever the form has an in-place editor, with its comment updated
- [x] The reject and request-changes prompts' note textareas carry `aria-required="true"` while the server requires them (`required` is already gone, #710); Phase 3 makes the request-changes one conditional
- [x] While a confirm prompt is open the form carries its intent in a hidden field, and a save carrying it re-renders the prompt with the typed note
- [x] "Saved at HH:MM UTC" beside the summary after a save, outside the live region; a refused save keeps the existing `Warning` notice in the polite region
- [x] Rephrase the unpublished-project banner so it is about values, not decisions: "This project is not published yet, so there is no published value to go back to and Revert is not offered. You can change any decision until you finish the review."
- [x] Page test: the review form carries the debounced change expression with both guards and renders no "Save review decisions" button
- [x] Handler test: a save carrying an open prompt's intent re-renders that prompt
- [x] Handler test: a save that arrives after the round ended creates no submission row and answers like a post against a finished round
- [x] E2E (`review-decisions.spec.ts`): change a field's decision, await the form's request, reload; the decision, badge and summary persist with no button pressed
- [x] E2E: text typed into an in-place editor survives an autosave set off by a decision change on another row
- [x] E2E: Enter in an in-place text input leaves every other field's decision as it was
- [x] E2E: type into a list row, press Remove at once; after the autosave settles and a reload, the row stays removed
- [x] E2E: with the reject prompt open and its note empty, a decision change elsewhere still saves and the prompt stays open
- [x] Update `web-e2e-tests/tests/support/review.ts`: `saveDecisions` waits for the autosave request instead of clicking a button
- [x] Update `docs/src/editor/review.md` ("The diff is one form…"): the form posts on change, the finish panel does not autosave, and the intent list loses "Save review decisions"
- [x] Run `just check && just test`; both pass
- [x] Run `just test-e2e-editor` and `just test-a11y-editor`; both pass
- [x] Run `eng:test-browser` on `/review/{shortcode}`; no defect reported
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: "Needs change" and a note per field

DEV-8512 (open question), DEV-8525 (reviewer side). Files: `core/src/review.rs`, `core/src/records.rs`, `web/src/handlers/review.rs`, `web/src/pages/review.rs`, `style/main.css`, `CONTEXT.md`, `docs/src/editor/review.md`.

```rust
// core/src/review.rs (illustrative)
pub enum Decision { Accept, Revert, NeedsChange }      // "needs_change"

pub struct FieldReview {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// The reviewer's note for this field, trimmed; `None` when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub const FIELD_NOTE_PREFIX: &str = "field-note";
```

- [x] `Decision::NeedsChange` with `as_str`/`parse` (`"needs_change"`)
- [x] `FieldReview.note`, included in `is_empty`; `FIELD_NOTE_PREFIX` beside `DECISION_PREFIX`
- [x] `review::decisions` reads `field-note.{field}` for changed rows, trimmed, empty as `None`; a substitute is kept for Accept and Needs change, never for Revert
- [x] `review::decisions` takes the stored `ReviewState` and keeps a changed row's stored `FieldReview` unchanged when the body has no `decision.{field}` key (the row was not rendered); `accept_all` still accepts such a row only when it has no stored decision
- [x] Unit test: a body without a changed row's decision key keeps its stored decision, substitute and note; a body with the key and an empty value clears the decision
- [x] `approval`: a new `ApproveRefusal::NeedsChange` naming the fields, checked before `Undecided`; the undecided count subtracts Needs change as well as Accept and Revert
- [x] `review::returnable(rows, state, general_note)`: refuses while any changed field is undecided, and refuses when the general note is empty unless at least one field is Needs change and every Needs change field has its own note
- [x] `ReviewOutcome::requires_note` no longer covers `ChangesRequested`; `finish` in `web/src/handlers/review.rs` runs `returnable` for request-changes, at the same step as `approval`, and maps each refusal to wording
- [x] The two tracing tallies in `web/src/handlers/review.rs` that count Accept and Revert count Needs change too
- [x] `decision_control` offers Needs change on every project field
- [x] `row_state` reads "Needs change" for it; `diff_row`'s tone gives it its own frame instead of the fallback
- [x] `summary` counts "N need change" and no longer counts them as "to review"
- [x] The Needs change colour in `style/main.css`, a stop whose text pair reaches 4.5:1 (pinned by `every_decision_value_has_its_colour_in_the_editor_stylesheet`)
- [x] Per-row `<details data-preserve-attr="open">` "Note for the depositor" with the textarea `field-note.{field}`, labelled with the field's name, open when a note exists or the decision is Needs change
- [x] `confirm_note`: the request-changes hint says the general note is optional when every field sent back has its own note
- [x] Unit test: a stored state without `note` still parses (old snapshots)
- [x] Unit test: Accept all remaining leaves a Needs change field as it is
- [x] Unit test: approve with a Needs change field is refused with `NeedsChange`, naming it
- [x] Unit tests for `returnable`: undecided refused; no Needs change and no general note refused; a Needs change field without a note and no general note refused; Needs change fields each with a note and no general note accepted
- [x] Handler test: request-changes with field notes and no general note writes the round, and the snapshot holds the notes
- [x] E2E: mark a field Needs change with a note, reload; decision and note persist
- [x] Update `CONTEXT.md` (**Decision**: Accept, Revert or Needs change; **Review state** holds a note per field). "Which the depositor reads as Please fix" moved to Phase 6, which builds it
- [x] Update `docs/src/editor/review.md` ("Ending a review round"): the request-changes gates and the note rule
- [x] Run `/dune:dune-map update` for `areas/deposit/editor`: `review::returnable` joins the gate sequences and key symbols beside `review::approval`
- [x] Run `just check && just test`; both pass
- [x] Run `just test-e2e-editor` and `just test-a11y-editor`; both pass
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: The returned draft keeps RDU's changes

DEV-8517 comment. Files: `core/src/review.rs`, `web/src/handlers/review.rs`, `docs/src/editor/review.md`.

- [x] `review::returned(submitted, state) -> ProjectDraft`: the submitted draft with the substitute of every Accept and Needs change field applied; `Some(Null)` removes the member; reverted fields keep the submitted value
- [x] `returned_draft` in `web/src/handlers/review.rs` builds the draft from `review::returned`, and its doc comment says why
- [x] Unit test: an accepted substitute and a Needs change substitute are applied; a reverted field keeps the submitted value; a `Null` substitute removes the member
- [x] Handler test: request-changes with an accepted substitute writes a draft holding the substitute
- [x] E2E (`review-outcomes.spec.ts`): substitute a value, request changes; the depositor's section page shows RDU's value
- [x] Update `docs/src/editor/review.md` ("What a finished round leaves…"): the returned draft carries RDU's substitutions, and a reverted field keeps the depositor's value
- [x] Run `just check && just test`; both pass
- [x] Run `just test-e2e-editor`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 5: A resubmission keeps the fields RDU accepted

DEV-8519, and DEV-8518 on the reviewer side. Files: `store/src/migrations/0002_review_round_submitted_payload.sql`, `store/src/schema.rs`, `store/src/review_rounds.rs`, `core/src/records.rs`, `core/src/review.rs`, `web/src/handlers/sections.rs`, `web/src/handlers/review.rs`, `web/src/pages/review.rs`, `docs/src/editor/review.md`, `CONTEXT.md`.

```rust
// core/src/review.rs (illustrative)
/// The decisions a resubmission starts with: the Accepts of `previous`, for fields the
/// depositor handed back as `returned(previous payload, previous state)` gave them.
/// Empty unless `previous` asked for changes and recorded its submitted payload, or
/// when either stored JSON does not parse. Copies the decision only.
pub fn carried_over(previous: Option<&ReviewRound>, resubmitted: &ProjectDraft) -> ReviewState
```

- [x] Migration `0002_review_round_submitted_payload.sql`: `ALTER TABLE review_rounds ADD COLUMN submitted_payload TEXT;`, with a comment giving the reason (what the ended submission held, since the row is deleted with the round; NULL for rounds before this column)
- [x] Append the migration's sha256 to `test_merged_migrations_are_never_edited` in `store/src/schema.rs`
- [x] `ReviewRound.submitted_payload: Option<String>`, written by `insert_round` and read by `map_row` and its `SELECT` in `store/src/review_rounds.rs`
- [x] `finish` in `web/src/handlers/review.rs` and `withdraw` in `web/src/handlers/sections.rs` set it from the submission's payload
- [x] Every test literal of `ReviewRound` gains the field (`a_round` in `store/src/review_rounds.rs`, and those in `web/src/handlers/review.rs` and `web/src/handlers/sections.rs`)
- [x] `review::carried_over` as above
- [x] `context` in `web/src/handlers/sections.rs` keeps the project's newest non-withdrawn round, and `submit` seeds the new submission's `review_state` with `carried_over` (`None` when empty) in its one `SubmissionRepository::create`
- [x] `context` in `web/src/handlers/review.rs` reads the project's newest non-withdrawn round; a read or parse failure logs and leaves no carried rows
- [x] Rows in `carried_over(previous, submitted)` that are still changed render inside a closed `<details data-preserve-attr="open">` "Accepted in the previous round (N)" at the end of the diff, inside the form, whatever their current decision
- [x] `OPEN_INVALID_EDIT` (`web/src/pages/review.rs`, DEV-8586) opens every enclosing `<details>`, not only the innermost: a carried row's "Edit" now sits inside the carried rows' `<details>`, and an invalid value there would otherwise stay hidden. E2E: an invalid value in a carried row's closed Edit opens both
- [x] Review rows whose submitted value differs from what the previous round returned carry a "Changed since the last round" badge
- [x] Store test: a round written with a submitted payload reads back with it; one without reads `None`
- [x] Unit tests for `carried_over`: newest round not ChangesRequested → empty; `submitted_payload` NULL → empty; unparseable payload or state → empty; value differs from the returned value → not carried; Revert and Needs change → not carried; an accepted `Null` substitute compares absent with absent; a carried entry has no substitute and no note
- [x] Handler test: after request-changes and a resubmission that changes one sent-back field, the new submission's state holds the previous Accepts, and the summary counts only the changed field to review
- [x] Handler test: request-changes, resubmit, withdraw, resubmit unchanged; the Accepts still carry over
- [x] Handler test: an autosave with the carried rows' `<details>` closed keeps their Accepts
- [x] E2E: the DEV-8519 scenario (accept most fields, send one back, fix it as the depositor, resubmit); the review shows one field to review, and approve succeeds after deciding it
- [x] Run `/dune:dune-map update` for `areas/deposit/editor`: durable state (`review_rounds.submitted_payload`; `submissions.review_state` gains the submit path as the writer of a new row's initial value), key symbols (`review::returned`, `review::carried_over`)
- [x] Update `docs/src/editor/review.md`: a new subsection on what a resubmission keeps, why carried rows stay in the form, and why a withdrawal does not reset it
- [x] Update `CONTEXT.md` (**Review round** records the submitted payload; new term **Returned draft**: the draft request-changes hands back, the submitted payload with every accepted and Needs change Substitution applied, `review::returned`; relationships: a Submission after a request for changes starts with the previous round's Accepts for fields whose value equals the Returned draft's)
- [x] Run `just check && just test`; both pass
- [x] Run `just test-e2e-editor` and `just test-a11y-editor`; both pass
- [x] Run `eng:test-browser` on a resubmitted review; no defect reported
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 6: The depositor sees what to fix

DEV-8517, DEV-8518, DEV-8525 (depositor side). Files: `core/src/review.rs`, `web/src/handlers/sections.rs`, `web/src/pages/section.rs`, `web/src/form/widgets.rs`, `web/tests/depositor_vocabulary.rs`, `web-e2e-tests/tests/`, `docs/src/editor/review.md`.

- [x] Core: one value built from the project's newest round, only when that round asked for changes (the rule `accepted_fields` follows today in `context`, `web/src/handlers/sections.rs`: after an approval, a rejection or a withdrawal the depositor sees no labels and no lock), replacing the `accepted_fields` list, so the lock and the labels read one value: per member, its decision, note, RDU's substitute and the depositor's submitted value, and the value the round returned (`review::returned`); for a round without `submitted_payload`, decisions and notes only
- [x] `SectionView` takes it; `field_row` (`web/src/form/widgets.rs`) keeps `Mode::Accepted` and `Mode::Editable` and renders the badge and a `{field id}-review` element once per field from a per-field annotation on `Rows`
- [x] Every editable control adds `{field id}-review` to its `aria-describedby` when the element exists
- [x] Accepted fields: badge "Accepted"; `ACCEPTED_BY_RDU` reworded without "fixed" ("RDU accepted this value. It stays as it is until the next review round.")
- [x] Please fix fields: badge "Please fix" (`Warning`), and the review element reads "Please fix:" followed by the reviewer's note
- [x] "Changed" badge on an editable field the round reviewed whose draft value differs from the returned value; none for a round without `submitted_payload`
- [x] Reverted fields: the review element reads "RDU kept the published value"
- [x] Substituted fields: the review element reads "Changed by RDU", only for a round with `submitted_payload`; a note on an accepted field is shown too
- [x] The strings branch on `Audience`, as `round_wording` does, so an RDU account reads them in the third person
- [x] Rail: a section with a Please fix field not yet changed shows a distinct `aria-hidden` glyph, and `rail_link_label` returns "`<title>`, N of M required, N fields to fix" (or "`<title>`, N fields to fix" for a section with no requirements)
- [x] Round box: a list named "Fields to fix" of the Please fix fields as links to their fields, each marked "Changed" once changed, plain text where the page renders no control
- [x] Round box: the substitutions list shows the depositor's value beside RDU's for a round with `submitted_payload`, and RDU's value alone otherwise
- [x] The general note stays in the round box and is optional
- [x] The rail mark and the round box list are hidden while the form is locked
- [x] Widget tests: Accepted wording; Please fix badge with the review element in the control's `aria-describedby`; Changed after an edit
- [x] Test across every registry field with an editable shape: the control references `{field id}-review` when the field carries a review annotation
- [x] Test: a review annotation on `accessRights` reaches the `accessRights.embargoDate` control
- [x] Unit tests for `rail_link_label`: required only, fields to fix only, both
- [x] Handler tests: rail mark present for the section with a Please fix field and gone once it is changed or the form is locked; round box lists the fields
- [x] Handler test: request-changes, resubmit, withdraw; the section page shows no Please fix label and no lock. Request-changes, resubmit, approve; the next draft shows none either
- [x] Handler test: a round without `submitted_payload` shows Accepted and the substitutions list with RDU's values, and no Changed or Changed by RDU labels
- [x] `web/tests/depositor_vocabulary.rs` passes with the new strings
- [x] E2E: the DEV-8517 scenario as the depositor (labels, rail mark, round box list, Changed after an edit)
- [x] Update `docs/src/editor/review.md` ("What a finished round leaves, and where the depositor reads it")
- [x] Update `CONTEXT.md` **Decision**: the depositor reads Needs change as "Please fix" (deferred from Phase 3, where it was not yet built)
- [x] Run `just check && just test`; both pass
- [x] Run `just test-e2e-editor` and `just test-a11y-editor`; both pass
- [x] Run `eng:test-browser` on a returned project's section pages; no defect reported
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Human Actions

| Id | Action | Who | When | Why not the agent |
|----|--------|-----|------|-------------------|
| H1 | If this PR is stacked on the roadmap Phase 2 PR, merge that one first | Owner | after ship | Merging is the owner's decision |
| H2 | Close DEV-8512, DEV-8515, DEV-8517, DEV-8518, DEV-8519 and DEV-8525 with a pointer to the PR, noting on DEV-8517 that the third-person banner sentence is RDU-only wording and unchanged | Owner | after ship | A reply to the reporter goes out under the owner's name |

## Acceptance Criteria

- [ ] A reviewer sees each field's decision at a glance: the checked segment has a check glyph and the decision's colour (DEV-8512)
- [ ] Every decision, in-place value and field note is saved when it changes; a reload shows it, and there is no "Save review decisions" button (DEV-8515)
- [ ] An open confirm prompt survives an autosave, and Enter in an in-place input never finishes or accepts anything
- [ ] Project fields offer Accept, Needs change, Not reviewed yet, and Revert where something is published
- [ ] Request changes is refused while any changed field is undecided, and when the general note is empty unless every field sent back as Needs change has its own note
- [ ] Approve is refused while any field is Needs change, naming the fields
- [ ] A reviewer's in-place change survives "Request changes": the depositor's returned draft holds it, and the depositor can still read their own value (DEV-8517 comment)
- [ ] After a resubmission, fields accepted in the previous round and handed back unchanged stay accepted, a withdrawal in between included, and only the others need a decision (DEV-8519)
- [ ] The depositor sees "Accepted", "Please fix" with the note, "Changed", "RDU kept the published value" and "Changed by RDU" on the fields they apply to; the rail marks sections with fields to fix; the round box lists them (DEV-8517, DEV-8518, DEV-8525)
- [ ] Rounds recorded before migration `0002` still render and carry nothing over
- [ ] Keyboard only: a reviewer can set every decision, open and write a field note, and finish a round without a pointer; focus stays on the radio and an opened note stays open after each autosave
- [ ] A screen reader hears "Please fix" and the note when tabbing to a sent-back field
- [ ] `just test-a11y-editor` passes on the review page and on a returned project's section page
- [ ] `just check && just test` and `just test-e2e-editor` pass

## Dependencies & Risks

- **Roadmap Phases 1 and 2 first, then DEV-8586 and DEV-8587.** #710 and #718 change `editor()`, `Rows`, `value_markup` and the review form; the plan is written against #718's tip. DEV-8586 (the review form opens the closed Edit of an invalid control) is a hard prerequisite of Phase 2: without it one invalid value stops every autosave silently. DEV-8587 (focus after Remove) touches the same rows and lands first to avoid a conflict.
- **Autosave changes an E2E helper used across specs** (`saveDecisions`); every review spec is touched in Phase 2.
- **The vocabulary rules** (REQ-2.1, REQ-2.2): the new depositor strings must avoid the forbidden words, and "Changed" or "Please fix" are field labels, not a sixth project state.
- **Planning B (DEV-8516)** reads the model this plan fixes: the fields marked Needs change and their notes.

## Risk Analysis & Mitigation

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| A carried Accept is erased by a later autosave because its row was not posted | L | H | `review::decisions` keeps the stored review of a row absent from the body (Phase 3); handler test in Phase 5 |
| An autosave closes the confirm prompt or is blocked by its empty required note | H without the guards | M | Finish-panel guard, no `required` attribute, prompt intent in a hidden field; tests in Phase 2 |
| Enter in an in-place input presses "Accept all remaining" | M | H | The hidden first-submit save from #710 stays; E2E in Phase 2 |
| An autosave after a row Remove posts the old rows and restores the removed row | L | M | Autosave skips while a fetch from the form is in flight; E2E in Phase 2 |
| An invalid value in a closed "Edit" silently stops every autosave | H without DEV-8586 | H | DEV-8586 (opens the Edit on `invalid`) merges before Phase 2 |
| Text typed during an in-flight autosave is overwritten by the response | L | L | Same trade-off as the section form, documented there; `change` trigger and 1 s debounce keep the window short |
| Carry-over accepts a value RDU never saw | L | H | Equality against `review::returned` of the recorded payload; NULL or unparseable payload carries nothing |
| A rolled-back build meets `"needs_change"` in stored state | L | M | `ReviewState::parse` falls back to an empty state with a logged error; the reviewer decides again |
| Four segmented options overflow at narrow widths | M | L | Wraps at 320px; `viewport.spec.ts` |

## Success Metrics

- Resubmitting the 1111 stage scenario after fixing one sent-back field shows "1 to review", where it shows "0 accepted · 27 to review" today.
- A full review of a 22-field submission needs no click on a save button.
- A depositor can name the fields to fix from the round box alone, without the general note.

## References

- Roadmap (local, not committed): `.claude/tmp/rdu-review-one-pass-roadmap.md`
- Linear: DEV-8512, DEV-8515, DEV-8517, DEV-8518, DEV-8519, DEV-8525; project P-DEV-434
- Editor v1 PRD, REQ-4.3 to REQ-4.5: `dasch-specs/specs/2026-05-08-rdu-metadata-editor/02-metadata-editor-v1-PRD.md`
- `core/src/review.rs`: `Decision`, `FieldReview`, `ReviewState::accepted_fields`, `ReviewState::substitutions`, `decisions`, `decided_draft`, `approval`
- `web/src/handlers/review.rs`: `act`, `context`, `finish`, `returned_draft`, `NOTE_REQUIRED`; `web/src/pages/review.rs`: `decision_control`, `diff_form`, `summary`, `diff_row`, `row_state`, `confirm_note`, `finish_choices`, `status`
- `web/src/handlers/sections.rs`: `context`, `submit`, `withdraw`; `web/src/pages/section.rs`: `AUTOSAVE_NOT_COMBOBOX`, `round_wording`, `round_details`, `rail_glyph`, `rail_link_label`, `mode_of`, `missing_href`; `web/src/form/widgets.rs`: `Mode`, `field_row`, `stated_row`, `fixed_badge`, `ACCEPTED_BY_RDU`
- `store/src/migrations/0001_initial.sql` (`submissions`, `review_rounds`); `store/src/review_rounds.rs` (`insert_round`, `map_row`, `list_for_shortcode`)
- `docs/src/editor/review.md`, `docs/src/editor/project-form.md` ("Autosave, and the sign-out warning"), `areas/deposit/editor/CONTEXT.md`, `areas/deposit/editor/CLAUDE.md`
- Earlier plans: `docs/specs/2026-11-03-editor-stage-triage/02-fix-editor-pre-prod-polish-plan.md` (morph and `value`), `docs/specs/2026-11-09-editor-visual-pass/01-test-editor-behaviour-lockdown-plan.md` (review E2E coverage)
- Learning: `docs/learnings/test-setup/insta-snapshot-accept-by-rename-keeps-assertion-line.md`
