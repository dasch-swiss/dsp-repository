# Execution Journal Archive: 01-feat-review-round-model-plan

## Phase 1

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 1.1 | dsp-repository | modules/mosaic/tiles/src/components/form/choice.css, modules/mosaic/tiles/src/components/form/radio_group/mod.rs, modules/mosaic/tiles/BUILD.bazel, modules/mosaic/playground/src/showcase/radio_group.rs | — | "Mosaic segmented radio group: check glyph", "Tile test: glyph rule and accessible name", "Playground showcase shows the checked mark" | checked segment shows a decorative `✓` (`content: "✓" / ""`), HighlightText in forced colours; tile test pins rule and label-only name; showcase text names the mark | choice.css § segmented control; radio_group/mod.rs § tests; owner: modules/mosaic/CLAUDE.md | — |
| 1.2 | dsp-repository | areas/deposit/editor/web/src/pages/review.rs, areas/deposit/editor/web/src/pages/snapshots/editor_web__pages__review__tests__review_diff*.snap | — | "Request changes and Accept all remaining use ButtonVariant::Outline" | both buttons render `btn-outline`; snapshots accepted with `cargo insta accept` semantics | review.rs § diff form buttons, finish_choices; owner: areas/deposit/editor/CLAUDE.md | — |
| 1.3 | dsp-repository | — (gate runs) | 1.1, 1.2 | "Run just check && just test", "Run just test-a11y-editor" | both pass on the phase's final tree | phase review step 1 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | 9c6a6c6b | segmented radio group's checked choice shows a decorative `✓` (`content: "✓" / ""`, fallback first); tile test pins the rule and label-only markup; showcase text names it | none |
| 1.2 | dsp-repository | complete | f58c88ee | "Request changes" and "Accept all remaining" use `ButtonVariant::Outline`; three `review_diff*` snapshots change only in those class names | none |
| 1-review-1a | dsp-repository | complete | 7b40ee48 | review fix (fixup of 9c6a6c6b): every segmented choice reserves the glyph's width so checking one does not shift its neighbours; `segmented()` doc names the glyph; test checks by substring | none |
| 1-review-1b | dsp-repository | complete | a62a4339 | review fix (fixup of f58c88ee): call-site comments say why the two buttons are Outline, not Secondary | none |
| 1-review-2a | dsp-repository | complete | 2f69b92f | review fix (fixup of 9c6a6c6b): `segmented()` doc names the reserved glyph width | none |
| 1-review-2b | dsp-repository | complete | 3e163cf2 | review fix (fixup of f58c88ee): Outline comment states what reviewers saw, no longer a general rule "Not now" contradicts | none |
| 1.3 | dsp-repository | complete | — (gate run at 3e163cf2) | `just check && just test` pass (115 tests); `just test-a11y-editor` 30 passed after `npm ci` in web-e2e-tests; also `just test-e2e-editor` 160 passed / 2 skipped, `just test-e2e-cpe` 120 passed | none |

## Phase 2

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 2.1 | dsp-repository | areas/deposit/editor/web/src/pages/{mod.rs,section.rs} | — | "AUTOSAVE_NOT_COMBOBOX (moved where both pages can use it)" (part) | constant shared from `pages`, section form unchanged | section.rs § form() (AUTOSAVE_NOT_COMBOBOX) | — |
| 2.2 | dsp-repository | areas/deposit/editor/web/src/pages/review.rs, web-e2e-tests/tests/support/review.ts, web-e2e-tests/tests/{review-row-controls,review-takeover}.spec.ts, docs/src/editor/review.md | 2.1 | "data-on:change__debounce.1s on #review-form…"; "Remove the visible Save review decisions…"; "Page test: debounced change expression…"; "Update support/review.ts saveDecisions…"; "Update docs/src/editor/review.md…" | form autosaves on change with three guards, no visible save, hidden save only with an in-place editor; E2E helpers no longer click a button | review.rs § diff_form(), finish(); docs § The diff is one form | — |
| 2.3 | dsp-repository | areas/deposit/editor/web/src/pages/review.rs, web/src/handlers/review.rs, web-e2e-tests/tests/review-not-now.spec.ts | 2.2 | "While a confirm prompt is open the form carries its intent…"; "Handler test: a save carrying an open prompt's intent…"; "E2E: with the reject prompt open…" | a save carrying the prompt field re-renders the prompt with the typed note; Not now still closes it | review.rs § confirm_buttons(); handlers § record(), asking() | — |
| 2.4 | dsp-repository | areas/deposit/editor/web/src/pages/review.rs | — | "The reject prompt's note textarea carries aria-required" | note textarea aria-required="true" | review.rs § confirm_note() | — |
| 2.5 | dsp-repository | areas/deposit/editor/web/src/pages/review.rs, web/src/handlers/review.rs, snapshots | 2.2 | "Saved at HH:MM beside the summary…" | saved answer shows "Saved at" in the summary, no success alert in the live region; refusal unchanged | review.rs § status(), summary(); handlers § record() | — |
| 2.6 | dsp-repository | areas/deposit/editor/web/src/pages/review.rs, snapshots | — | "Rephrase the unpublished-project banner…" | banner reads the plan's sentence | review.rs § unpublished_banner() | — |
| 2.7 | dsp-repository | areas/deposit/editor/web/src/handlers/review.rs | — | "Handler test: a save that arrives after the round ended…" | late autosave answers Nothing to review, no submission row | handlers tests § a_terminating_action_on_an_already_finished_submission_is_reported | — |
| 2.8 | dsp-repository | web-e2e-tests/tests/{review-decisions,review-row-controls}.spec.ts | 2.2, 2.3 | "E2E (review-decisions.spec.ts): change a decision…reload"; "E2E: text typed…survives"; "E2E: Enter…"; "E2E: type into a list row, press Remove…" | four browser tests pass under just test-e2e-editor | specs § review-decisions, review-row-controls | — |
| 2.9 | dsp-repository | — | 2.1-2.8 | "Run just check && just test"; "Run just test-e2e-editor and just test-a11y-editor" | all gates green | — | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 2.1 | dsp-repository | done | 02db382e | AUTOSAVE_NOT_COMBOBOX moved to `pages` (preparatory; its checkbox is ticked with 2.2) | — |
| 2.2 | dsp-repository | done | e0e9d9e5 | #review-form autosaves on change (combobox, finish-panel and in-flight guards); visible save removed; hidden save rendered where an in-place editor is; saveDecisions dispatches a change and awaits the post; docs updated. E2E not yet run (after 2.3) | — |
| 2.3 | dsp-repository | done | 6698acc6 | hidden `prompt` field carries the open prompt's intent; any save re-renders it with the typed note; "Not now" posts `intent=not-now`; handler test + E2E (reject prompt open, decision change) | — |
| 2.4 | dsp-repository | done | 8463658b | aria-required="true" on the note textarea of both note prompts (provisional: both, see Deviations); E2E suite green after 2.2-2.3 (161 passed, 2 skipped) | — |
| 2.5 | dsp-repository | done | f2971a02, 9ad6a137 | Notice::Saved carries the time; "Saved at HH:MM UTC" beside the tally; success alert gone from the live region; fixup: maudfmt cannot parse an or-pattern arm in html! (the earlier `just fmt` failure was hidden by a /dev/null redirect) | — |
| 2.6 | dsp-repository | done | de165263 | unpublished banner reworded per plan; docs sentence updated | — |
| 2.7 | dsp-repository | done | 7aecba70 | handler test: an autosave after Approve answers 404 Nothing to review and recreates no submission | — |
| 2.8 | dsp-repository | done | 0c7d4a10 | four E2E tests (persist w/o button, typed text survives, Enter keeps decisions, Remove race with held answer); canary: without `!$_posting` the Remove test fails | — |
| 2-review-1a | dsp-repository | done | 83fa9958 | fixup of e0e9d9e5: autosave validates the form itself (Datastar's refused form fetch never settles, `_posting` stuck true, Critical, canary-confirmed); a save held while a post is in flight re-fires after it (`_resave` + data-effect); hidden save first in every review form (Enter on a radio pressed "Accept all remaining", verified in Chromium); guard built from FINISH_ID | — |
| 2-review-1b | dsp-repository | done | ea873e33 | fixup of 6698acc6: prompt passed to region(), `finishes()` predicate, stale "plain save" comments, tests for a row action and a bogus `prompt` | — |
| 2-review-1c | dsp-repository | done | 79507ec6 | fixup of f2971a02: `shell::format_time` beside `format_instant` | — |
| 2-review-1d | dsp-repository | done | 9c9e4357 | fixup of 0c7d4a10: `formPost` helper, Remove test awaits the held autosave, badge scoped to the Name row | — |
| 2-review-2a | dsp-repository | done | 5ea1a3d9 | fixup of e0e9d9e5: invalid-value E2E checks "stores nothing" from a second page before the recovery save; diff_form comment trimmed | — |
| 2-review-2b | dsp-repository | done | a6a5a019 | fixup of 6698acc6: review.md said a row action answers without the prompt (false since 6698acc6); test comment and assertion order | — |
| 2-review-2c | dsp-repository | done | 12490348 | fixup of f2971a02: format_time doc states its contract | — |
| 2-review-2d | dsp-repository | done | 834daea3 | fixup of 0c7d4a10: Enter test uses formPost | — |
| 2.9 | dsp-repository | done | — | gates at 834daea3: `just check` exit 0; `just test` 115 tests pass; `just test-e2e-editor` 165 passed, 2 skipped; `just test-a11y-editor` 30 passed | — |

## Phase 3

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 3.1 | dsp-repository | areas/deposit/editor/core/src/review.rs, areas/deposit/editor/web/src/handlers/review.rs | — | "FieldReview.note … FIELD_NOTE_PREFIX"; "decisions takes the stored ReviewState …"; "Unit test: a body without a changed row's decision key …"; "Unit test: a stored state without note still parses" | notes read for changed rows, trimmed; a row absent from the body keeps its stored review; accept_all fills only an undecided absent row | core/src/review.rs § FieldReview, decisions; handlers/review.rs § act, record | — |
| 3.2 | dsp-repository | areas/deposit/editor/core/src/review.rs, areas/deposit/editor/web/src/handlers/review.rs, areas/deposit/editor/web/src/pages/review.rs, areas/deposit/editor/style/main.css | 3.1 | "Decision::NeedsChange"; "decisions reads field-note … substitute kept for Accept and Needs change"; "approval: ApproveRefusal::NeedsChange"; "tracing tallies"; "decision_control offers Needs change"; "row_state … diff_row's tone"; "summary counts N need change"; "Needs change colour"; UTs accept-all leaves Needs change, approve refused with NeedsChange | Needs change is offered, stored, counted, coloured and refuses approval naming the fields | core/src/review.rs § Decision, approval, decided_draft; pages/review.rs § summary, diff_row, row_state, decision_control; style/main.css decision colours | — |
| 3.3 | dsp-repository | areas/deposit/editor/web/src/pages/review.rs, areas/deposit/editor/web/src/handlers/review.rs | 3.1 | "Per-row <details data-preserve-attr=open> Note for the depositor …" | each changed row has a note disclosure posting field-note.{field}, open (unpreserved) when a note exists or Needs change, preserved otherwise | pages/review.rs § edit_disclosure, diff_row, ReviewRow; handlers/review.rs § review_rows | — |
| 3.4 | dsp-repository | areas/deposit/editor/core/src/review.rs, areas/deposit/editor/core/src/records.rs, areas/deposit/editor/web/src/handlers/review.rs, areas/deposit/editor/web/src/pages/review.rs, areas/deposit/editor/web-e2e-tests/tests/review-outcomes.spec.ts | 3.2, 3.3 | "review::returnable"; "requires_note no longer covers ChangesRequested; finish runs returnable"; "confirm_note hint"; UTs for returnable; handler test request-changes with field notes | request-changes refused while undecided, and without a general note unless every Needs change field has a note; aria-required conditional | core/src/review.rs § approval; records.rs § requires_note; handlers/review.rs § finish; pages/review.rs § confirm_note | — |
| 3.5 | dsp-repository | areas/deposit/editor/web-e2e-tests/tests/review-decisions.spec.ts, areas/deposit/editor/web-e2e-tests/tests/support/review.ts | 3.3 | "E2E: mark a field Needs change with a note, reload" | decision and note persist across a reload | review-decisions.spec.ts | — |
| 3.6 | dsp-repository | areas/deposit/editor/CONTEXT.md, docs/src/editor/review.md | 3.4 | "Update CONTEXT.md"; "Update docs/src/editor/review.md (Ending a review round)" | docs state the three decisions, field notes and the request-changes gates | CONTEXT.md § Decision, Review state; review.md § Ending a review round | — |
| 3.7 | dsp-repository | ARCH-MAP.md | 3.4 | "Run /dune:dune-map update for areas/deposit/editor" | review::returnable listed beside review::approval; editor fingerprint fresh | ARCH-MAP.md § areas/deposit/editor | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 3.1 | dsp-repository | done | 2485cbfc | FieldReview.note + FIELD_NOTE_PREFIX; decisions takes the stored state and keeps an unposted row's review; 4 core UTs; one handler test body now posts its decision key | — |
| 3.2 | dsp-repository | done | 0b7ef32d | Decision::NeedsChange end to end on the RDU page: control option, badge, amber row tone, summary count, bg-warning-600 segment, ApproveRefusal::NeedsChange first, tallies; snapshots accepted | — |
| 3.3 | dsp-repository | done | 04b7473d | per-row note disclosure (field-note.{field}, Mosaic textarea, sr-only label naming the field), forced open on note or Needs change, preserved otherwise; ReviewRow.note | — |
| 3.4 | dsp-repository | done | 94c8d115 | review::returnable (Undecided, NoteRequired{unnoted}) + field_notes_suffice; requires_note reject/withdraw only; finish re-renders the prompt per refusal; prompt aria-required/hint conditional; 4 core UTs, 3 handler tests; outcomes E2E decides every field | — |
| 3.5 | dsp-repository | done | 3803cda8 | E2E: Short description Needs change + note persist through a reload, then back to Revert; helpers noteDisclosure/fieldNote; review-decisions, review-outcomes, review-not-now specs pass (21) | — |
| 3.6 | dsp-repository | done | d96ed323 | CONTEXT.md Decision/Review state/relationship; review.md field-note namespace, unposted-row rule, note disclosure, approve NeedsChange gate, request-changes gates; "Please fix" deferred to Phase 6 | — |
| 3.7 | dsp-repository | done | 339ce0c2 | dune-map update of areas/deposit/editor only: returnable/ReturnRefusal/field_notes_suffice in gate sequences and key entities, note textareas in the validity rule; fingerprint 5b259a5d517e -> 63c19330be89, map date 2026-12-17; no AskUserQuestion confirmation (executor has none; the brief authorises the update) | — |
| 3-review-1a | dsp-repository | done | 887d2b4e | fixup of 0b7ef32d: one undecided count (review::undecided) for approval, the save tally and the page summary; accepted_fields doc; handler test approve refused on Needs change | — |
| 3-review-1b | dsp-repository | done | 3e729239 | fixup of 94c8d115: ReturnRefusal::{NoteRequired, FieldNotesRequired{fields}}; requires_note renamed always_requires_note; stale docs on approval, finish, RoundSummary::note; undecided-refusal test asserts no round | — |
| 3-review-1c | dsp-repository | done | 349249dd | fixup of 2485cbfc: test pins no registry id under decision./field-note.; decisions doc trimmed to a pointer | — |
| 3-review-1d | dsp-repository | done | fe35fd46 | fixup of d96ed323: review.md names always_requires_note | — |
| 3-review-2a | dsp-repository | done | 3884872a | fixup of 94c8d115: needs_change_rows the one definition (approval, field_notes_suffice, returnable); returnable collects it once | — |
| 3-review-2b | dsp-repository | done | ea869fe1 | fixup of 0b7ef32d: ReviewView::undecided documented as the page's mirror of review::undecided | — |
| 3-review-2c | dsp-repository | done | f5da6a29 | fixup of 339ce0c2: editor fingerprint refreshed to 10b89345d438 after the fixes | — |

### Settled deferrals
- [settled] Phase 3: the `CONTEXT.md` **Decision** clause "which the depositor reads as \"Please fix\"" moved to Phase 6, which builds that label: `CONTEXT.md` describes the code as built (`areas/deposit/editor/CLAUDE.md`). Phase 3 wrote the rest of the entry. Added as a Phase 6 checkbox.
  settled: 2026-12-17, the clause landed in b5d4af4e

## Phase 4

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 4.1 | dsp-repository | areas/deposit/editor/core/src/review.rs | — | "`review::returned(submitted, state) -> ProjectDraft`…"; "Unit test: an accepted substitute and a Needs change substitute are applied…" | `returned` applies Accept and Needs change substitutes, `Null` removes, Revert keeps submitted; shares the substitute-apply step with `decided_draft` | core/src/review.rs § decided_draft, ReviewState; owner: D5 | — |
| 4.2 | dsp-repository | areas/deposit/editor/web/src/handlers/review.rs, areas/deposit/editor/core/src/repository.rs | 4.1 | "`returned_draft` … builds the draft from `review::returned`, and its doc comment says why"; "Handler test: request-changes with an accepted substitute writes a draft holding the substitute" | request-changes writes `review::returned`; doc comments on `returned_draft` and `ReviewRoundRepository::request_changes` say why | web/src/handlers/review.rs § returned_draft, tests § requesting_changes_*; core/src/repository.rs § request_changes | — |
| 4.3 | dsp-repository | areas/deposit/editor/web-e2e-tests/tests/review-outcomes.spec.ts | 4.2 | "E2E (`review-outcomes.spec.ts`): substitute a value, request changes; the depositor's section page shows RDU's value" | RDU substitutes the accepted Name before request changes; the depositor's locked Name reads RDU's value | web-e2e-tests/tests/review-outcomes.spec.ts § request-changes tests; support/review.ts openEdit | — |
| 4.4 | dsp-repository | docs/src/editor/review.md | 4.2 | "Update `docs/src/editor/review.md` (\"What a finished round leaves…\")…" | the section says the returned draft carries RDU's substitutions and a reverted field keeps the depositor's value | docs/src/editor/review.md § What a finished round leaves | — |
| 4.gates | dsp-repository | — | 4.1-4.4 | "Run `just check && just test`; both pass"; "Run `just test-e2e-editor`; it passes" | both pass at the phase review, ticked then; no commit | phase review step 1 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 4.1 | dsp-repository | complete | 952b8c75 | `review::returned` applies Accept and Needs change substitutes (`Null` removes via `ProjectDraft::set`), keeps a reverted field's submitted value; unit test | none |
| 4.2 | dsp-repository | complete | 3c2698a8 | `returned_draft` writes `review::returned`; doc comments on it and on `ReviewRoundRepository::request_changes` say why; handler test reads an accepted substitute back from the written draft | none |
| 4.3 | dsp-repository | complete | 057e5277 | E2E: RDU edits the accepted Name before request changes; the depositor's locked Name reads RDU's value (fails against the old handler) | none |
| 4.4 | dsp-repository | complete | 9904278a | review.md: the returned draft carries RDU's substitutions, a reverted field keeps the depositor's value, the depositor's original of a substituted field is held nowhere after the round | none |
| 4-review-1a | dsp-repository | complete | ddd48d5d | fixup of 4.1: drop the speculative doc sentence on `returned`; unit test pins an undecided substitute is not handed back; no shadowing local | none |
| 4-review-1b | dsp-repository | complete | 799a4afa | fixup of 4.2: shorter `returned_draft` doc; store test no longer claims the draft carries the submitted payload | none |
| 4-review-1c | dsp-repository | complete | 177822c5 | fixup of 4.4: review.md reverted-field lock sentence; CONTEXT.md Substitution entry names `review::returned` | none |

### Settled side findings
- [settled] Phase 4: from `returned_draft` writing `review::returned` until `review_rounds.submitted_payload` lands (Phase 5), the depositor's own value of a field RDU substituted survives nowhere after a request for changes (the draft holds RDU's value, the round's snapshot only the substitute); `docs/src/editor/review.md` says so, and Phase 5 must update that sentence when the column lands.
  settled: 2026-12-17, docs updated in f9e1d077
- [settled] Phase 4: `docs/src/editor/review.md` "The submitted payload is never rewritten" and the handler module doc justify keeping the submitted value beside a substitution; that holds only while the submission row lives. Phase 5's `submitted_payload` restores it after the round; update both then (dune-reviewer DUNE-004).
  settled: 2026-12-17, docs updated in f9e1d077

## Phase 5

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 5.1 | dsp-repository | store/src/migrations/0002_review_round_submitted_payload.sql, store/src/schema.rs, store/src/review_rounds.rs, core/src/records.rs, web/src/handlers/review.rs, web/src/handlers/sections.rs | — | "Migration 0002", "Append the migration's sha256", "ReviewRound.submitted_payload", "finish and withdraw set it", "Every test literal of ReviewRound", "Store test: a round written with a submitted payload" | every outcome writes the submission's payload to review_rounds.submitted_payload; a pre-migration row reads None | store/src/review_rounds.rs § insert_round/map_row; handlers/review.rs § finish; handlers/sections.rs § withdraw | — |
| 5.2 | dsp-repository | core/src/review.rs | 5.1 | "review::carried_over as above", "Unit tests for carried_over" | carried_over copies only Accepts whose resubmitted value equals returned(previous payload, previous state) | core/src/review.rs § returned | — |
| 5.3 | dsp-repository | web/src/handlers/sections.rs | 5.2 | "context in sections.rs keeps the newest non-withdrawn round, submit seeds review_state", "Handler test: request-changes, resubmit, withdraw, resubmit unchanged" | a resubmission's review_state holds the previous round's carried Accepts | handlers/sections.rs § context, submit | — |
| 5.4 | dsp-repository | web/src/handlers/review.rs, web/src/pages/review.rs, web/src/pages/snapshots/* | 5.2 | "context in review.rs reads the newest non-withdrawn round", "Rows in carried_over ... render inside a closed details", "Handler test: after request-changes and a resubmission ...", "Handler test: an autosave with the carried rows' details closed keeps their Accepts" | carried rows sit in a closed details "Accepted in the previous round (N)"; summary counts only the changed field to review | handlers/review.rs § context, review_rows; pages/review.rs § diff_form | — |
| 5.5 | dsp-repository | web/src/handlers/review.rs, web/src/pages/review.rs | 5.4 | "Review rows whose submitted value differs ... Changed since the last round badge" | a row differing from the previous return carries the badge | pages/review.rs § diff_row | — |
| 5.6 | dsp-repository | web-e2e-tests/playwright.config.ts, web-e2e-tests/tests/review-resubmission.spec.ts | 5.4 | "E2E: the DEV-8519 scenario" | the resubmitted review shows one field to review and approve succeeds after deciding it | web-e2e-tests/tests/review-outcomes.spec.ts (pattern) | — |
| 5.7 | dsp-repository | web/src/pages/review.rs, web-e2e-tests/tests/review-resubmission.spec.ts | 5.6 | "OPEN_INVALID_EDIT opens every enclosing details ... E2E" | an invalid value in a carried row's closed Edit opens both disclosures | pages/review.rs § OPEN_INVALID_EDIT | — |
| 5.8 | dsp-repository | docs/src/editor/review.md, web/src/handlers/review.rs (module doc), areas/deposit/editor/CONTEXT.md | 5.5 | "Update docs/src/editor/review.md", "Update CONTEXT.md" | docs describe the carry-over, the submitted payload and the Returned draft | docs/src/editor/review.md; Phase 4 side findings | — |
| 5.9 | dsp-repository | ARCH-MAP.md | 5.8 | "Run /dune:dune-map update for areas/deposit/editor" | ARCH-MAP.md lists submitted_payload, the submit path as initial writer, review::returned and review::carried_over | dune:dune-map | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 5.1 | dsp-repository | done | 30b35b58 | migration 0002 adds review_rounds.submitted_payload; every outcome (finish, withdraw) writes the submission's payload; store round-trip test, upgrade test uses the real 0002 | — |
| 5.2 | dsp-repository | done | 7f6937f1 | core review::previous_round (newest non-withdrawn round that asked for changes with a payload; Err on parse failure) and review::carried_over (Accept decision only, equality with the returned value); unit tests | — |
| 5.3 | dsp-repository | done | bc461412 | sections context keeps the rounds; submit seeds review_state with carried_over (None when empty, logged parse failure carries nothing); handler tests for carry-over and withdraw-then-resubmit | — |
| 5.4 | dsp-repository | done | 98bc135a | review context reads the answered round (logged failure → no carried rows); carried rows render in a closed details 'Accepted in the previous round (N)' after the others; handler tests for the summary and an autosave without the carried keys | — |
| 5.5 | dsp-repository | done | 2c6d823f | ReviewRow.changed_since from the previous round's returned draft; Info badge 'Changed since the last round'; handler test | — |
| 5.6 | dsp-repository | done | 31b1a890 | E2E review-resubmission.spec.ts on new shortcode 0828: request changes, fix, resubmit, one field to review, carried group closed, badge, approve | — |
| 5.7 | dsp-repository | done | ddc14ac1 | OPEN_INVALID_EDIT opens every enclosing details; snapshots accepted; E2E for an invalid value in a carried row's closed Edit | — |
| 5.8 | dsp-repository | done | f9e1d077 | review.md 'What a resubmission keeps' plus the payload sentences Phase 4 flagged; handler module doc scoped; CONTEXT.md Review round, Returned draft, relationship | — |
| 5.9 | dsp-repository | done | 096988e9 | dune-map update for areas/deposit/editor: key symbols, durable state (submitted_payload, two review_state writers), invalid-control rule; fingerprint f5d5df914c33 | — |
| 5.9a | dsp-repository | done | 08e64e3a | amend! of 096988e9: scope docs(docs) → docs(arch-map), the repo's precedent for ARCH-MAP commits | — |
| 5-review-1a | dsp-repository | done | b0d87b89 | PreviousRound::{unchanged, carries}: one comparison and one carry rule; tests for only-withdrawals and a round that decided nothing | — |
| 5-review-1b | dsp-repository | done | e474a84a | sections::answered_round shared log-and-carry-nothing step; tests: accepted field edited after a withdrawal does not carry, unreadable round still submits | — |
| 5-review-1c | dsp-repository | done | f66d23ef | approve handler test asserts submitted_payload (every outcome now pinned) | — |
| 5-review-1d | dsp-repository | done | e81a9745 | review_rows computes carried/changed_since in one pass via PreviousRound; Context drops carried; degrade-path handler test | — |
| 5-review-1e | dsp-repository | done | c66ccd47 | carried group forced open (not preserved) while a row in it is not Accepted, holds a note or has a forced Edit; page test | — |
| 5-review-1f | dsp-repository | done | 387ea9ba | static test pins the ancestor walk of OPEN_INVALID_EDIT | — |
| 5-review-1g | dsp-repository | done | 55fe810e | review.md forced-open rule; persistence.md names 0002 and the submitted_payload column | — |
| 5-review-1h | dsp-repository | done | 360f9ce5 | ARCH-MAP editor fingerprint refreshed (42193355b4b2) | — |
| 5-review-2a | dsp-repository | done | 0a2cf13b | review handler's repository read renamed read_answered_round; answered_round names one function | — |
| 5-review-2b | dsp-repository | done | 81892a06 | carried_rows doc trimmed to the constraint; ReviewRow::carried doc points at PreviousRound::carries; autosave test comment corrected | — |
| 5-review-2c | dsp-repository | done | 6cd4ef34 | ARCH-MAP names PreviousRound::{unchanged, carries} and sections::answered_round; fingerprint e0441fa1325c | — |
| 5-gate | dsp-repository | done | — | phase gate at 6cd4ef34: just check, just test (115 targets), just test-e2e-editor (170 passed), just test-a11y-editor (30 passed) | — |

### Settled side findings
- [settled] Phase 5: the accepted-field lock compares registry ids with the accepted top-level member, so an accepted `accessRights` leaves `accessRights.embargoDate` editable (the plan's Technical considerations, "Key space"; pre-existing). Carry-over compares the whole member, so an edit there does not carry (security-reviewer, Suggestion).
  settled: 2026-12-17, the lock maps a registry id to its member by its first segment, commit bb671adc

## Phase 6

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 6.1 | dsp-repository | core/src/review.rs | — | "Core: one value built from the project's newest round …" | `RoundReview` per member: decision, note, substitute, submitted and returned value (payload rounds only); registry id maps by first segment | core/src/review.rs § ReviewState, returned, previous_round | — |
| 6.2 | dsp-repository | core/src/form/submit.rs, web/src/handlers/sections.rs, web/src/pages/section.rs, web/src/form/widgets.rs (test call) | 6.1 | "`SectionView` takes it" (lock half); "a review annotation on `accessRights` reaches `accessRights.embargoDate`" (lock half) | the lock and every former `accepted_fields` reader read the value, only while the newest round asked for changes; an accepted `accessRights` locks `accessRights.embargoDate` | web/src/handlers/sections.rs § context, apply_posted; web/src/pages/section.rs § SectionView::mode_of | — |
| 6.3 | dsp-repository | modules/mosaic/tiles/src/components/form/{shell,text_field,textarea,select,radio_group,checkbox_group,repeatable_list}/… | — | (preparatory for "Every editable control adds `{field id}-review` …") | each field tile takes one outside element id, named first in `aria-describedby` | modules/mosaic/tiles/src/components/form/shell.rs § FieldShell, group_shell | — |
| 6.4 | dsp-repository | web/src/form/widgets.rs, web/src/pages/section.rs | 6.2, 6.3 | `field_row` annotation; describedby; Accepted wording; Please fix; Changed; Reverted; Substituted; Audience; widget tests; every-field test; accessRights test | badge and `{id}-review` element once per field from `Rows`; every editable control describes itself by it; strings branch on `Audience` | web/src/form/widgets.rs § field_row, stated_row, control; owner: CONTEXT.md § Decision | — |
| 6.5 | dsp-repository | web/src/pages/section.rs, web/src/handlers/sections.rs (tests) | 6.4 | Rail mark; `rail_link_label` unit tests; rail half of "hidden while locked"; rail handler test | a section with an unchanged Please fix field shows a distinct aria-hidden glyph and "N fields to fix" in its label, only while editable | web/src/pages/section.rs § rail, rail_link_label, rail_glyph | — |
| 6.6 | dsp-repository | web/src/pages/section.rs, web/src/handlers/sections.rs | 6.4 | Round box "Fields to fix"; substitutions with the depositor's value; general note optional; box half of "hidden while locked"; round box handler test | the round box lists Please fix fields as links (Changed once changed), and the depositor's value beside RDU's for a payload round | web/src/pages/section.rs § round_details, substitution | — |
| 6.7 | dsp-repository | web/src/handlers/sections.rs (tests) | 6.4 | Handler tests: resubmit+withdraw / resubmit+approve show no labels; round without payload | the lifecycle and pre-0002 cases pinned at the handler | web/src/handlers/sections.rs § tests | — |
| 6.8 | dsp-repository | web/tests/depositor_vocabulary.rs | 6.6 | "`web/tests/depositor_vocabulary.rs` passes with the new strings" | the new depositor strings are rendered by the vocabulary test and pass | web/tests/depositor_vocabulary.rs | — |
| 6.9 | dsp-repository | web-e2e-tests/tests/review-resubmission.spec.ts (or a new spec) | 6.6 | E2E DEV-8517 scenario | labels, rail mark, round box list, Changed after an edit, in the browser | web-e2e-tests/tests/review-resubmission.spec.ts | — |
| 6.10 | dsp-repository | docs/src/editor/review.md, areas/deposit/editor/CONTEXT.md | 6.6 | review.md update; CONTEXT.md **Decision** "Please fix" | docs describe the depositor's per-field states as built | docs/src/editor/review.md § What a finished round leaves | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 6.1 | dsp-repository | complete | 356044e9 | core `RoundReview`: per member decision, note, substitute, submitted and returned value; `member_of` first-segment mapping | none |
| 6.2 | dsp-repository | complete | bb671adc | lock and every former `accepted_fields` reader read `RoundReview` via `Context::returned`; first-segment lock covers `accessRights.embargoDate` | none |
| 6.3 | dsp-repository | complete | 7cad1fd6 | mosaic form tiles take `.described_by(id)`, named first in `aria-describedby`; `group_shell` takes a `FieldShell` | none |
| 6.4 | dsp-repository | complete | 091dfaa7 | per-field `Annotation` on `Rows`: Accepted / Please fix / Changed badges and `{id}-review` element, named first in every top-level control's describedby; Audience-branched strings | none |
| 6.5 | dsp-repository | complete | e9e687b4 | rail diamond and "N fields to fix" (label and visible line) for unchanged Please fix fields, by member, hidden while locked; handler tests via `returned_with` | none |
| 6.6 | dsp-repository | complete | 76e843ca | round box "Fields to fix" links in form order (Changed once changed, plain text without a control) and "RDU's value" / "Your value" for a payload round | none |
| 6.7 | dsp-repository | complete | ed335a37 | handler tests: resubmit+withdraw and resubmit+approve show no labels or lock; a pre-0002 round shows decisions, notes and RDU's values only | none |
| 6.8 | dsp-repository | complete | a0b9a7a7 | vocabulary test renders a returned draft's labels and round box in every depositor section and asserts each new string rendered | none |
| 6.10 | dsp-repository | complete | b5d4af4e | review.md describes the returned draft's labels, rail mark and Fields to fix list; CONTEXT.md Decision reads Needs change as "Please fix" | none |
| 6.9 | dsp-repository | complete | 9e54bb4c | E2E: depositor's returned draft shows Accepted, Please fix with describedby, rail mark and Fields to fix list, then Changed after an autosave | none |
| 6-review-1a | dsp-repository | complete | 94089190 | one substitution rule (`FieldReview::substitution`, Accept/Needs change only) for `returned`, `ReviewState::substitutions` and `RoundReview` (rust-, simplicity-, dune-reviewer) | none |
| 6-review-1b | dsp-repository | complete | 6b4d4546 | context log line no longer says no field is locked on a payload-only parse failure; stale review test message (consistency-, dune-reviewer) | none |
| 6-review-1c | dsp-repository | complete | 7a6f8b4e | badges and review element after the control; sr-only "Changed." in the element; funding kind radio not described (accessibility-, design-reviewer) | none |
| 6-review-1d | dsp-repository | complete | b947a674 | rail counts only sent-back fields this reader has a control for, via shared `sent_back`; membership not adjacency; forced-colours diamond (accessibility-, rust-, design-reviewer) | none |
| 6-review-1e | dsp-repository | complete | b77bc3db | Fields to fix list reads `sent_back`; RDU reads "A reviewer's value" (simplicity-, consistency-, design-reviewer) | none |
| 6-review-1f | dsp-repository | complete | ce9d3e77 | review.md states RoundReview is built for any outcome; CONTEXT Returned draft names the depositor's "Changed" (reference-, dune-reviewer) | none |
| 6-review-2a | dsp-repository | complete | 5c8b9a09 | sr-only "Changed." carries its own space; funding kind radio says why it is not described (simplicity-, dune-reviewer re-review) | none |
| 6-review-2b | dsp-repository | complete | 75dd4416, 6222d442 | `sent_back` names Needs change once, one dedup pass, computed once per rail render; `SentBack<'_>` for clippy (simplicity-, dune-reviewer re-review) | none |
| 6-review-2c | dsp-repository | complete | 063573c9 | Fields to fix list takes `sent_back` first in one let-else (simplicity-reviewer re-review) | none |
| 6-review-2d | dsp-repository | complete | 527e0b63 | CONTEXT Substitution names `FieldReview::substitution`, Returned draft sentence split; review.md rail/list rule; `ReviewState::substitute` doc (dune-, consistency-reviewer re-review) | none |
