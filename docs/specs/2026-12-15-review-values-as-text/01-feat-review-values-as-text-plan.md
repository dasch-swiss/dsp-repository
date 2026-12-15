---
title: "feat: The review page shows values as text, empty fields included"
type: feat
date: 2026-12-15
author: "Marcin Procyk"
status: implemented
repository: dsp-repository
linear: DEV-8513, DEV-8514, DEV-8521
---

# feat: The review page shows values as text, empty fields included

## Overview

Three issues from the first real review (project 0831) on RDU's review page, `areas/deposit/editor/web/src/pages/review.rs`, built on Phase 1 of the "RDU reviews a submission in one pass" roadmap (the agent scope is already threaded into `ReviewView`, and the in-place editor's Add and Remove are wired):

1. **DEV-8513.** Lists and nested values read "1 entry" / "5 entries". Every structured value renders as text, on the review page and on the depositor's read-only fields.
2. **DEV-8514.** The Submitted column shows the full edit form. It shows the value as text; the in-place editor opens through a per-row "Edit" disclosure rendered by the server. The Published column collapses where nothing is published.
3. **DEV-8521.** A field empty on both sides has no row. Every registry field gets a row, empty ones marked "Not set" with their tier, and the fields needed before publication are flagged.

One PR, one commit per issue in that order. No stack: the three issues change the same view, and reviewers gain nothing from merging them apart.

## Problem Statement / Motivation

A reviewer cannot check a value they cannot see. `value_markup` (`web/src/form/widgets.rs:258`) knows strings and language maps; everything else falls through to `count_summary`. The same function renders the depositor's locked and accepted fields, so stage project 1111 shows Keywords, Disciplines, Spatial coverage and DaSCH project URL as counts too (comment on DEV-8513). The top-level `accessRights` member has no registry entry (the registry knows `accessRights.accessRights` and `accessRights.embargoDate`), so its row is labelled with the raw key.

The Submitted column renders the depositor's control for every editable changed row (`submitted_side`, `review.rs:1131`), with hints, counters, dropdowns and row buttons, so the page is long and two values cannot be compared at a glance.

The diff is the union of top-level members on both sides (`core/src/review.rs` module docs, `diff` at `:259`), so a field absent from both, such as 0831's Contact point, has no row, while a present-but-empty `legalInfo: []` shows "Not set". The reviewer cannot see that a field the project needs before publication is missing.

## Proposed Solution

Decisions taken in the clarify step (owner's design call for DEV-8514; the rest decided in the owner's place and listed for veto in the PR body):

- **One read-only renderer, dispatched on the field's `Shape`** (`core/src/form.rs:390`), shared by project fields and entity fields, with id special cases for `legalInfo` (folded in from `legal_info_display`), the top-level `accessRights` member and an organisation's `address`. Agent ids resolve to names through the `AgentScope`, with the review's `Precedence::Published` and the depositor's `Precedence::Proposed`. A value whose shape is unknown renders structurally (text, list, members as a definition list), so no field says "N entries" again; `count_summary` is deleted.
- **The Submitted column is text.** A changed, not reverted, editable row adds a native `<details>` whose `<summary>` reads "Edit", holding the existing control. Closed by default; `open` when the outgoing value has a format finding on that field; otherwise the reader's own open state survives a Datastar morph through `data-preserve-attr="open"` (the roles disclosure's pattern, `widgets.rs:1449`). Inputs in a closed `<details>` still post, so a save keeps a substitute exactly as today. No page-wide mode, no client-side state.
- **The Published column collapses** for a project with no published counterpart and for an entity proposal of operation New: the row renders the Submitted (or Proposed) column alone, caption kept. The existing banner explains the project case.
- **Empty fields get rows at the web layer.** `review_rows` appends a row for every registry field whose id is a top-level member with no diff row, in `SECTIONS` order. Core `diff` is untouched, so approval gates, Online detection and the submit gate's "nothing to review" count do not change.
- **Empty is one predicate.** `editor_core::form::obligation::has_value` (today private, `obligation.rs:88`) becomes public and decides emptiness for the review rows; a row whose outgoing value is empty shows its tier pill and "Not set". A field whose hint says it is needed before publication carries a Warning badge "Needed before publication" while empty, and such a row shows in the default changed-only view as well. The flag never blocks approval: which fields gate what is Decision C's (DEV-8533).

## Alternative Approaches Considered

- **Rendering by field id instead of by shape.** One `match` on ids covers the project form but not entity members (`givenNames`, `affiliations`, `sameAs` share shapes with project fields), and a contract field added later would fall back to a count. Rejected.
- **Keeping `count_summary` as the fallback (cheapest shape).** Fails the issue for any member outside the registry: a new contract member reads "2 entries" again. The structural fallback costs a dozen lines.
- **A page-wide edit mode or a client-side toggle for DEV-8514.** Out of scope by the owner's decision: it adds browser state the server cannot see.
- **A Mosaic disclosure tile.** Mosaic has none (`modules/mosaic/tiles/src/components` holds no details or disclosure tile); the editor already uses native `<details>` for the roles group and for "What the depositor submitted". Adding a tile for one call site is speculative; native `<details>`/`<summary>` is the recorded deviation.
- **Keeping the count on the review surface.** DEV-7684 (`docs/specs/2026-11-03-editor-stage-triage/02-fix-editor-pre-prod-polish-plan.md`) special-cased `legalInfo` and kept "N entries" on the review surface; its stated reason was scope ("the review snapshots are unchanged"), not a case for counts. DEV-8513 asks for exactly the generalisation that plan deferred, so this is not a reversal of a design reason.
- **Raw `<a>` for value links (as `legal_info_entry` does).** Mosaic's `link` tile (`modules/mosaic/tiles/src/components/link/mod.rs:31`) with `.rel("noopener noreferrer")` is the design system's link; the renderer uses it, and `legal_info_entry` moves to it when it is folded in. No `target="_blank"`: a reviewer's tab stays where they are.
- **Adding empty rows in core `diff`.** Every consumer of `diff` (approval, Online detection, submit's change count) would see rows that change nothing. Kept at the web layer.
- **Interleaving the empty rows with the diff rows in section order.** Re-sorting the diff changes the order of every existing row and snapshot for a small reading gain; the empty rows are appended as one group.
- **Matching "needed before publication" by a list.** A second list next to the hint would drift from the wording the depositor reads; the hint is the source (matched case-insensitively on "before the project can be published": `typeOfData` writes it lower-case after a dash, the others start a sentence with "Needed"), with a test pinning today's four fields by id.

## Technical Considerations

- **Shapes and stored JSON** (`core/src/form.rs`): `AttributionRows` `[{contributor, contributorType: [role]}]`; `AgentRows` `[id]`; `FundingRows` `[{funders: [id], number?, name?, url?}]` or a plain string; `PublicationRows` `[{text, pid?: {url}}]`; `ReferenceRows` `[{type, url, text?}]`; `TextOrReferenceRows` rows that are a reference (has `url`) or a language map; `MultilingualRows` `[language map]`; `StringList(Languages)` language codes (`editor_core::languages::name_for_code`); `StringList(Closed)`, `StringRows` `[string]`; `Url(UrlSlot)`: `url` is the legacy array `[primary, secondary]` or an object with a `url` member (`core/src/draft.rs:292-306`), `secondaryUrl` an object `{type, url}` with no `text` (`draft.rs:412`); `Choice`, `Text` strings. Role values are raw strings, shown trimmed.
- **Links.** A value is a link only when it starts with `https://` or `http://` (`legal_info_entry`'s rule: `javascript:` in an `href` would run), rendered through Mosaic's `link` tile with `rel="noopener noreferrer"`; anything else is escaped text (Maud's default; never `PreEscaped`).
- **A stored value that does not match its shape** (a funding string, a legacy `url` array, a hand-edited member) renders through the structural fallback, never a panic, a blank or a count.
- **Maud.** Shape dispatch is a plain Rust `match` returning `Markup`, not `@match` on a call (maudfmt rewrites it into a block that fails `clippy::blocks_in_conditions`); nested markup passed to a tile is bound to a `let` or built by a `fn -> Markup` helper first (`CONVENTIONS.md`).
- **Unresolved agent ids.** With a scope, an id nothing holds renders the id with "(not found)": RDU needs the mechanism named, and the depositor's views resolve every id their own draft references. Without a scope (a deployment with no data directory), the id bare, as the editable widgets do.
- **Depositor vocabulary.** The depositor's read-only fields are all registry fields with known shapes, so no raw member key reaches a depositor; `web/tests/depositor_vocabulary.rs` gets a fixture with attributions and contact points so a resolved name, never `person-NNN`, is asserted.
- **Morph.** The review region is re-sent on every write; the vendored Datastar (`public/vendor/datastar.js`) leaves alone the attributes the *incoming* element names in `data-preserve-attr`, and resets the rest. `open` is preserved only where the server does not force it, so a forced `open` always wins (the roles disclosure's reasoning, `widgets.rs:1391-1397`). There is no script-free path to keep working: a row action answers Datastar only (ADR-0004).
- **Entity rows** have no in-place editor today (`entity_member_row` renders values only) and get no "Edit" disclosure.
- **Empty rows are inert.** They are unchanged rows: no decision control, no Edit, and no part of `changed()`, `undecided()` or `decided()`, so the hidden default save, the Save and Accept-all buttons and the summary counts are as before.
- **CSS.** The new classes are Tailwind literals in `web/src/**`, which the editor's Tailwind entry already scans; `#review-form` rules (`style/main.css:56`) colour only the decision radios, which stay outside the disclosure.
- **Tests that move.** Snapshots `review_diff`, `review_diff_saved`, `review_diff_unpublished` (`web/src/pages/snapshots/`) change and are re-accepted with `just snap-accept <bazel test target>` (justfile), never by renaming `.snap.new`. Handler tests asserting contributor and funder names in the in-place editor (`handlers/review.rs` around `:2573` and `:2599`) still pass, since the editor is still rendered inside the disclosure. The E2E specs that fill `#review-form input[name="name"]` or press row controls (`review-decisions`, `review-not-now`, `review-outcomes`, `review-takeover`, `review-row-controls`) open the row's "Edit" first.

### Accessibility

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|-----------------|-------------------------|---------------|---------------------|--------------|---------------|
| Read-only value (lists, references, agents) | Native `ul`/`dl`; Mosaic `link` tile for links | Links only are focusable | List semantics; a value of several entries is a group labelled by the field label, on the review page the field label plus its column caption so the Published and Submitted groups differ (`role="group" aria-labelledby`, as `legal_info_display`) | Plain text, never an input with `disabled` or `readonly` | None |
| "Edit" disclosure | Native `details`/`summary` (no Mosaic tile) | `summary` in tab order after the row's decision control, before "What the depositor submitted"; Enter or Space toggles; focus stays on `summary`; after a row action the morph keeps the existing focus behaviour of the in-place editor | `summary` markup: visible "Edit" then `span.sr-only` " {field label}"; expanded state from the native element. "What the depositor submitted" also gets the field label sr-only | Shown only where the row is editable; absent (not disabled) on reverted, unchanged and uneditable rows | Unchanged: save outcomes go to the existing `aria-live` status region |
| Collapsed Published column | Existing value grid: `VALUE_COLUMNS` loses `md:grid-cols-2` and the column its `md:border-l` | Unchanged | Caption "Submitted"/"Proposed" kept; the new-value marking stays as on a changed row | Column absent, not empty | The banner, rendered before the rows, states nothing is published |
| Empty-field row | Existing row frame; tier pill from `widgets::labelled` (`widgets.rs:2714`); Mosaic `badge` Warning | No new focusable element | Tier pill as text ("Recommended"); flag as a `badge` with text "Needed before publication", never colour alone. Warning per Mosaic's rule (the reader must act: the project cannot be published without it) | Read-only | None |

Contrast pairs to measure: the "Edit" summary text on the row background; the Warning badge; links inside a struck-through published value (`OLD_VALUE`) and on the new-value background (`NEW_VALUE`). Reflow: the single-column row and the disclosure at 320px width.

## Implementation Phases

#### Phase 1: Structured values render as text (DEV-8513)

- [x] Add the shape-dispatched read-only renderer in `areas/deposit/editor/web/src/form/widgets.rs`, taking the field's shape (or `None`), the member name, the value, and the agent scope with its precedence; it handles every `Shape` variant listed under Technical Considerations
- [x] Fold `legal_info_display` into the renderer as the `legalInfo` case, keeping its markup and tests
- [x] Render the top-level `accessRights` member as its choice plus the embargo date when one is stored, each labelled with its registry label, and label the review row "Access rights" (the label of `accessRights.accessRights`)
- [x] Render an organisation's `address` member as its members, labelled from `entity::ADDRESS_MEMBERS`, in their display order
- [x] Replace `count_summary` with the structural fallback (text, list, members as a definition list) and delete `count_summary`
- [x] Thread the agent scope into `stated`, `stated_row` and `value_display` through `Rows`, so the depositor's locked and accepted fields name their agents (`Precedence::Proposed`)
- [x] Use the renderer on the review page: project rows (`row_values`, `submitted_side`, `submitted_original`) and entity member rows (`entity_member_row`, with the scope threaded from `entity_rows_section`), with `Precedence::Published`
- [x] Use the renderer in the depositor's "Values RDU changed before deciding" list (`pages/section.rs` `round_details`), with the field's shape and the section view's scope
- [x] Unit test in `widgets.rs`: a value that does not match its shape (a funding string, a legacy `url` array) renders its text through the structural fallback
- [x] Unit tests in `widgets.rs`: attributions render each contributor's name and roles; contact points and funders render names, an unknown id renders "(not found)"; keywords and alternative names render each text with its language; disciplines and temporal coverage render a reference's text and link and a text row's text; spatial coverage renders the place name and source; data languages render language names from codes; publications render the text and the PID link; a `javascript:` URL is never an `href`; a member outside the registry renders its contents, never a count
- [x] Unit test on the review page: a proposed person's given names, affiliations (organisation name) and authority records, and a proposed organisation's address, render as text
- [x] Unit test on the review page: the `accessRights` row is labelled "Access rights" and shows the choice
- [x] Extend `web/tests/depositor_vocabulary.rs` with a section rendered `locked` (a `SectionView` with `locked: Some(..)`; today every case passes `None`) holding attributions and a contact point; no `person-NNN` or `organization-NNN` in the stripped text
- [x] Unit test in `pages/section.rs`: the "Values RDU changed before deciding" list names the contact point RDU substituted, not its id
- [x] Update `docs/src/editor/project-form.md` (the line that says the review surface keeps the entry count) and `docs/src/editor/review.md` (read-side rendering)
- [x] Run `bazel test //areas/deposit/editor/...` (targeted, as the repository `CLAUDE.md` prescribes while iterating; `just test` runs at the end); it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: The Submitted value as text, editing behind "Edit" (DEV-8514)

- [x] In `submitted_side` (`pages/review.rs:1132`), render the outgoing value as text for every row, and for a changed, not reverted, editable row add a `<details>` whose `<summary>` is visible "Edit" plus `span.sr-only` with the field label, holding `editor(view, row)`, placed before "What the depositor submitted"
- [x] Give the "What the depositor submitted" summary the field label sr-only, so the two disclosures in one row have distinct names
- [x] Render the disclosure `open` when the outgoing value has a format finding on the field, and carry `data-preserve-attr="open"` only when it is not forced open
- [x] Collapse the Published column in `row_values` when `view.published` is false: one full-width column captioned "Submitted"
- [x] Collapse the Published column in `entity_member_row` for a proposal of operation New: one column captioned "Proposed"
- [x] Unit test: a changed editable row renders the value as text and the control inside a closed `details` whose summary names the field
- [x] Unit test: a row whose outgoing value has a format finding renders its disclosure open, without `data-preserve-attr`
- [x] Unit test: a reverted row and an unchanged row render no disclosure
- [x] Unit test: an unpublished project's rows render no "Published" caption; a published project's row does
- [x] Re-accept the `review_diff*` snapshots with `just snap-accept` and read the diff: only the text rendering, the disclosure and the column collapse change
- [x] Update the E2E specs that fill the in-place editor or press its row controls (`review-decisions`, `review-not-now`, `review-outcomes`, `review-takeover`, `review-row-controls` under `areas/deposit/editor/web-e2e-tests/tests/`) to open the row's "Edit" first
- [x] E2E in `review-row-controls.spec.ts`: open "Edit", add a row, and the disclosure is still open after the region is replaced
- [x] E2E: open "Edit" on the name row, type a new value, save; the row reads the new value as text with "Accepted · edited" once accepted, and the disclosure starts closed on a reload
- [x] E2E, keyboard only: Tab reaches the name row's "Edit" summary, whose accessible name contains "Name"; Enter opens it; the next Tab lands in the name input
- [x] Update `docs/src/editor/review.md` (the in-place editor sits behind "Edit"; the unpublished section's columns)
- [x] Run `bazel test //areas/deposit/editor/...`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: Empty fields have rows (DEV-8521)

- [x] Make `editor_core::form::obligation::has_value` public, documented as the one emptiness predicate the review rows also read
- [x] Add `Field::needed_before_publication` in `core/src/form/registry.rs`, true where the hint contains "before the project can be published", compared case-insensitively, with a test pinning exactly `url`, `typeOfData`, `dataLanguage` and `contactPoint`
- [x] In `handlers/review.rs` `review_rows`, append one row per top-level member that a registry field names (a dotted id such as `accessRights.embargoDate` names its parent, `accessRights`) and no diff row holds, in `SECTIONS` order, every audience: `published` and `submitted` `None`, `changed` false; the `accessRights` row is labelled as in Phase 1
- [x] On the review page, any row whose outgoing value is empty (`has_value` false, whether appended or a diff row such as `legalInfo: []` or a cleared field) shows its label through `widgets::labelled` (with the tier pill) and "Not set"; a field needed before publication also shows a Warning badge "Needed before publication"
- [x] `ReviewView::visible` (`pages/review.rs:526`) shows, in the changed-only view, every empty row needing publication, besides the changed rows
- [x] The "This submission changes nothing" note (`pages/review.rs:744`) shows when `view.changed()` is zero, whatever else is visible, with its wording unchanged
- [x] Unit test: a submission without `contactPoint` on either side renders a Contact point row with "Recommended", "Not set" and "Needed before publication", in both filters, and no decision control
- [x] Unit test: `contactPoint: []` present and unchanged on both sides renders the same flagged row in the changed-only view
- [x] Unit test: an empty Optional field (e.g. `provenance`) renders only under "Show every field", with "Optional" and "Not set"
- [x] Unit test: the appended rows add nothing to the counts in the summary (accepted, to review, changes)
- [x] Handler test: approval of a submission with every change decided succeeds while Contact point is empty (the flag does not gate)
- [x] Update `docs/src/editor/review.md` (rows for empty fields, the flag)
- [x] Correct the module docs of `core/src/review.rs`: the diff stays the union of members, the page adds the empty registry fields, and `accessRights.accessRights` is dotted too
- [x] Run `bazel test //areas/deposit/editor/...`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Acceptance Criteria

- [ ] No review row and no depositor read-only field renders "entry" or "entries" for a stored value
- [ ] Proposed person: given names, family names, affiliations (organisation names) and authority records read as text; proposed organisation: the address reads as text
- [ ] The `accessRights` row is labelled "Access rights" and shows the access-rights value
- [ ] The depositor's locked and accepted fields show keywords, disciplines, spatial coverage and the DaSCH project URL as text
- [ ] The Submitted column shows text; the in-place editor is reachable through "Edit" on each changed, editable, not reverted row, and a save keeps a reviewer's edit
- [ ] An unpublished project and a New proposal render without a Published column
- [ ] Every top-level member a registry field names has a row under "Show every field"; empty ones read "Not set" with their tier; Contact point, Type of data, Data languages and DaSCH project URL, when empty, carry "Needed before publication" and show in the default view
- [ ] Keyboard only: Tab reaches each "Edit" summary, Enter opens it, Tab moves into the control, and the summary's accessible name includes the field label (the Phase 2 keyboard E2E, plus `eng:test-browser` on the review page)
- [ ] `just check`, `just test` and `just test-e2e-editor` pass

## Dependencies & Risks

- Builds on Phase 1 (review page bug fixes), which this branch's base already holds.
- `data-preserve-attr` keeps a disclosure open across a morph only where the server does not force it; the E2E row-control test proves the behaviour in a browser, since no server test can.
- Snapshot churn hides regressions if accepted blindly; the snapshot deliverable reads the diff.
- The "needed before publication" rule reads hint text; the pinning test fails when the wording changes, which is the intended prompt to look.

## Success Metrics

- `grep -rn "count_summary" areas/deposit/editor` returns nothing.
- A review page for a submission like 0831 (empty contact point) shows the Contact point row in the default view.

## References

- Roadmap: Phase 2 of the "RDU reviews a submission in one pass" roadmap (Linear project P-DEV-434)
- Precedent for one structured field: DEV-7684, `legal_info_display` (`web/src/form/widgets.rs:165`)
- Disclosure with morph-preserved state: `web/src/form/widgets.rs:1393-1453`
- Emptiness: `core/src/form/obligation.rs:88`
- Learnings: `docs/learnings/test-setup/insta-snapshot-accept-by-rename-keeps-assertion-line.md`; dasch-specs `learnings/best-practices/maudfmt-adoption-no-check-mode-and-clippy-gotchas.md` (bind `@let` before `@match` on a call; no non-trivial `html!` as a call argument)
