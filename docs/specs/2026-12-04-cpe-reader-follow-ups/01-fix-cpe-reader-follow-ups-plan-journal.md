---
plan: docs/specs/2026-12-04-cpe-reader-follow-ups/01-fix-cpe-reader-follow-ups-plan.md
target_repo: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/cpe-interactive-hardening
base_commit: 30e4b16b379495fd6e7034d182d0c919cd1d3b6b
branch: feature/dev-8028-cpe-follow-ups-from-checking-the-reader-on
started: 2026-12-04
problem: >
  Follow-ups from checking the CPE reader on Alice (0854) and from the hardening stack's review: an
  incoming-links row that links into a compound parent whose detail page hosts no reader ignores `?page=`
  silently (DEV-8085); the docs misstate the per-project style.css decision (DEV-8086); the page title
  overflows at 320 px; the contents rail sits below the whole chapter on narrow screens; the contents
  layout has no arrow-key paging; the viewer's error state wraps and clips its bar (DEV-8028).
symptoms:
  - At 320 px the contents rail is ~15,900 px down, after the chapter
  - The page title breaks "Wonderla|nd" without a hyphen at 320 px
  - A failed image shows a red shadow-DOM error and clipped, dead controls
  - "?page=" on a compound parent's page without a compound-viewer is ignored without a message
status: complete
autonomy: decide
---

# Execution Journal: 01-fix-cpe-reader-follow-ups-plan

## Repos

| repo | base_commit | branch | merge_strategy | status | pr |
|------|-------------|--------|----------------|--------|----|
| dsp-repository | 30e4b16b | feature/dev-8028-cpe-follow-ups-from-checking-the-reader-on | rebase | complete | #677 |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|-------------------|
| 1 | reviewed | dsp-repository@cc1410f2 | 1 |
| 2 | reviewed | dsp-repository@df31b659 | 0 |
| 3 | reviewed | dsp-repository@8355d374 | 1 |
| 4 | reviewed | dsp-repository@4d6e72cb | 2 |
| 5 | reviewed | dsp-repository@40b103b8 | 2 |
| 6 | reviewed | dsp-repository@3769f63b | 2 |

## Archived phases

- Phase 1: 2 chunks, ids 1.1 to 1.2, highest number 1.2, in 01-fix-cpe-reader-follow-ups-plan-journal-archive.md
- Phase 2: 1 chunk, id 2.1, highest number 2.1, in 01-fix-cpe-reader-follow-ups-plan-journal-archive.md
- Phase 3: 2 chunks, ids 3.1 to 3.2, highest number 3.2, in 01-fix-cpe-reader-follow-ups-plan-journal-archive.md
- Phase 4: 3 chunks, ids 4.1 to 4.3, highest number 4.3, in 01-fix-cpe-reader-follow-ups-plan-journal-archive.md
- Phase 5: 3 chunks, ids 5.1 to 5.3, highest number 5.3, in 01-fix-cpe-reader-follow-ups-plan-journal-archive.md
- Phase 6: 3 chunks, ids 6.1 to 6.1-r2, highest number 6.1, in 01-fix-cpe-reader-follow-ups-plan-journal-archive.md

## Chunk queue

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|

## Deferrals

- Phase 1: ARCH-MAP.md fingerprint for `areas/access/cpe` is stale after this phase (dune-reviewer DUNE-001); refresh it once with `/dune:dune-map update` at the final review, since Phases 2-6 touch the same component.

## Deviations

- Phase 3: provisional: the plan's checkboxes ask for `hyphens: auto` on `.record__title`, `.cv-member__title`, `.cv-compound-head__title` and for grid.css:81 to say `hyphens: auto`. Committed: none of the four declarations; shell.css's `h1, h2, h3 { hyphens: auto }` already applies to all four headings, so grid.css's `manual` override is removed instead. Computed `hyphens` is `auto` on each, as decided (title.spec.ts checks the two page titles). Alternatives set aside: keep the redundant declarations (consistency-reviewer: dead weight, suggests hyphenation was missing). Commit e586cf2a.
- Phase 3: proposed: decided `font-size: clamp(2.25rem, 10vw, 3.75rem)` on the page title. Accessibility-reviewer (WCAG 1.4.4, Warning): between 360px and 600px viewports the size is pure `10vw`, so text-only resizing (browser default font size, Firefox zoom text only, mobile text scale) does not change the title there; browser zoom does. Proposal: a rem term in the preferred value, e.g. `clamp(2.25rem, calc(0.5rem + 9vw), 3.75rem)` (~36.8px at 320, re-tune to 36). Not applied: it changes the owner-decided value.
- Phase 6: provisional: the plan names a status `p` with `:empty { display: none }` beside a wrapper holding the icon, the frame and the button. Committed: the status `p` holds two spans (message, and the mono `HTTP 404` detail line), each written by `data-text` only while `$viewerError`; no `:empty` rule (an empty `p` takes no height in the flex column, and keeping it displayed avoids unhiding a live region). The wrapper is `display: contents`, so the icon is ordered above the text. Alternatives set aside: detail inside the hidden wrapper (not announced); the `:empty` rule (adds a display toggle on the live region). Commit 13f71fc5.
- Phase 6: provisional: the stage icon is the existing `Icon::X` glyph (the plan says an existing `svg.ico` glyph without naming one; the design artboard was not reachable from this run). Alternatives: a new image-off glyph (a new icon, outside "existing"). Commit 13f71fc5.
- Phase 6: provisional: the e2e case "info.json 404 answered before DataStar loads" runs on the sequence snapshot fixture with the image viewer's module placed before DataStar's. On a served page DataStar's module precedes the viewer's (`document_head`), and module scripts run in document order, so delaying datastar.js delays the viewer too and the early failure cannot happen there; the `data-init` seeding is a safeguard for another order or host. Commit 13f71fc5.

## Side findings

- Phase 1: the two couplings of `IncomingLinksParentWithoutReader` are held by back-pointer comments only: the parent pick shared with the `incoming_links` row query (`query.rs`), and `page_class_binding` repeated on raw pages. A shared predicate or a parity test would enforce them (dune-reviewer DUNE-002/004, Suggestion).
- Phase 1: the check counts every member of the source class, not only those linking to the page, so a class mixing members under readable and unreadable parents can warn for rows that never appear; accepted in the plan, no test pins it.
- Phase 1: `partner_href` / `reader_entry_href` (annotation partners) rely on the same unchecked `member_href` reader assumption; left out by plan decision D3.
- Phase 1: `docs/src/cpe/config-language.md` still says "see the validation table below" at two pre-existing spots (~1417, ~1589); the target is the *Validation surface (boot-time)* list, not a table.
- Phase 2: review Suggestions on the config-language.md "Per-page CSS" bullet, not applied: word order "It first needs" (simplicity); the bullet label is page-level while the new text is per-project (consistency); "yet"/"today" are status words (reference-reviewer; "not supported yet" is the owner's wording, kept); an imperative "do not add a style.css loader before DEV-8187" and a pointer in areas/access/cpe/CONTEXT.md near the interim-assets paragraph, and an ADR-0012/media anchor for "delivery through the VRE bridge" (dune DUNE-001/002).
- Phase 3: inside a narrow `book` container the reader's `.record__title` stays `--size-7` (42px, D6), larger than the fluid 36px of a plain record or narrative h1 below a 420px viewport; the reader's "shorter head" rule now makes its title the larger one on a phone (consistency-reviewer). Not pinned by any test.
- Phase 3: title.spec.ts hand-copies the page shell and the stylesheet list that rail-layout.spec.ts also holds; a shared `tests/support/` helper (dune DUNE-002), or the plain-record markup read from a `resource_detail` snapshot (consistency), would remove the copies. Its overhang/sideways checks cannot see hyphenation (no word in the title needs breaking, and shell.css's `overflow-wrap: break-word` prevents overflow anyway); the computed `hyphens` value is the guard. Both projects (js/nojs) run the same CSS-only assertions.
- Phase 3: the fluid clamp is written in editorial.css and record.css; a `--size-title` token in tokens.css would make it one value (dune DUNE-001, ivan, simplicity; Suggestion after the ceiling became `var(--size-8)`).
- Phase 3: `just lint-e2e` fails in `areas/deposit/editor/web-e2e-tests` (Biome format errors in files this phase does not touch); that suite has no node_modules in this worktree, so `npx` fetches a newer Biome. The CPE lines of the recipe pass.
- Phase 3: hyphenation of `.cv-member__title` and `.cv-compound-head__title` (both `h2`) now rests on shell.css's `h1, h2, h3` rule alone, which no test pins for them; changing either element to a non-heading would lose it silently (dune re-review DUNE-001, Suggestion). title.spec.ts's 480px comment restates the test name (simplicity, Suggestion).
- Phase 4: `pageKey` now pages on Left/Right from any `summary` and from links in the opened rail list or a collapsed `details.cv-index` (ivan, accessibility, maud-datastar: Warning). Not changed: it is plan decision D8 (`.pk` only; the summaries and index links do not use the arrows). The accessibility reviewer notes a keyboard user arrowing inside the opened narrow list gets a chapter turn that closes it; a screen-reader check at the final review would settle whether `.cv-toc__list` should be excluded too.
- Phase 4: the summary reuses `.cv-index__cap` (owner: reuse the cv-index details pattern), so a restyle of the collapsed index restyles the rail toggle too (dune DUNE-001); its `--ink-faint` 12px uppercase label is the same pair `.cv-index__cap` and `.cv-toc__cap` already use, and its contrast is unmeasured (accessibility, Warning; browser check at the final review, `--ink-muted` if it fails).
- Phase 4: the 860px breakpoint is a literal in record.css and again in rail-layout.spec.ts (`width <= 860`), not tied like the header breakpoint is (dune DUNE-002). The opened narrow list keeps the desktop `max-height` scroll cap, a short scroll region at 400% zoom (accessibility, Suggestion; the plan keeps the cap). Summary name reads "Contents · 3 parts 02 Chapter 2" with no cue that the second part is the current entry (accessibility, Suggestion). `current_name` and `list_markup` format the ordinal separately (maud-datastar, simplicity: a shared member-at-ordinal helper). The disclosure is described in four doc comments of compound_viewer.rs (simplicity). The tab-order e2e skips `chromium-nojs` though the page runs no script (consistency).
- Phase 5: review findings not fixed, by reason. Owner-decided (D4, D11, the plan's checklist): `rel` on both pagers (simplicity), dropping the pages-layout e2e cases and the overlapping unit tests (simplicity). Refuted: focus lost when a swap turns the focused step into an inert span (maud-datastar); the `_compound` response restores focus to the article (module doc of `render_cv_root`, `router.rs` `compound_fragment_response`).
- Phase 5: `cpe.pageKey`'s exclusion list has no `video`, `audio`, composite widget roles or horizontally scrollable regions (accessibility, maud-datastar, ivan; Warning/Suggestion). The `contents` layout renders none of them today (its scan is an `img`); D8 keeps the list to `.pk`. Revisit if a member property can render media or a scroll region.
- Phase 5: the head pager's count "07 / 13" is read without context ("zero seven slash thirteen") between two links (accessibility, Warning on 1.3.1). Not changed: owner-decided compact pager without live region, and the main pager's count uses the same unlabelled form; options are `aria-hidden` on the head count or a visually hidden "7 of 13". Screen-reader check at the final review.
- Phase 5: keycaps and `aria-keyshortcuts` show without JavaScript too, where the keys do nothing (ivan, Suggestion; the `pages` layout already does this). Keycap and count contrast are estimated, not measured (accessibility; browser check at the final review). The keycap shows while focus is on the picker or an input, where `pageKey` stands aside (dune DUNE-006).
- Phase 5: simplicity/Rust Suggestions not applied: `contents_head` and `head_markup` as closures rather than a free fn; `render_head_pager`'s six parameters; `Step` as consts; tests pin attribute order in long strings; `.pg__key` is one long CSS line with a `.pg--reader` override.
- Phase 5: re-review Suggestions not applied: the six "serves this snapshot" doc lines could be one note above the tests module; `rel=(Step::Prev.rel())` in `render_reader_pager` is longer than the literal; derives on `CvRoot`/`PagerRole` wider than used; `markup.ts`'s `existsSync` check and `swapTo`'s one-line guard overlap other checks (simplicity). The spec-to-snapshot link and `STYLESHEETS` against `document_head` are held by comments and a late e2e failure, not a `just test` check (dune DUNE-002/003). The plan file still names `PAGES_KEYS_EXPR` (specs are historic; consistency).
- Phase 6: the clip check in viewer-error.spec.ts (bar inside `.rv-unit` at 320×640 and 1280×900) also passes with the old `minmax(12rem, 1fr)` canvas floor (checked by reverting it): at those sizes the floor does not bind. A shorter viewport or a longer banner would make the check discriminate.
- Phase 6: review round 1, not applied: the stage-message tests in media.rs mirror the markup (simplicity; the plan's checklist asks for them); a shared builder for the crop-error and thumbnail-error marks (dune DUNE-001; the plan chose inline consts); no unit test that `viewer-error` resets `$expand`/`$rail` (dune DUNE-004; the WIDER e2e covers `inert`); `cpe.viewerErrorStatus` has no guard for a non-object detail (maud-datastar, Suggestion).
- Phase 6: accessibility, for the final review's screen-reader and browser check: focus drops to the body when a focused bar control hides on a failure; the viewer's own "Loading…" status is not CPE's; Try again's target is 1.5rem high (meets 2.5.8's 24px minimum, below 2.5.5's 44px); hiding `::part(error)` leaves no message when DataStar does not load (plan-accepted).
- Phase 6: re-review (round 2 cap reached), not applied: the `render.rs` string asserts for `viewer-opened` and the host marks check presence, not behaviour (simplicity would drop them, dune would keep them and name the spec; kept); the README "Client → server" contract has no test holding it to the JS (dune DUNE-002/003); the two spec retry tests repeat a reset-click-poll triple (simplicity). ARCH-MAP.md fingerprint for CPE is the Phase 1 deferral.

## Owner decisions

- answered: 2026-12-04. The owner took the session's recommendation on every open entry:
  - Phase 3: no per-title `hyphens` declarations. Accepted.
  - Phase 6: the status spans, the `Icon::X` stage icon and the early-failure fixture. Accepted.
  - Keycaps hidden while focus is in the viewer or the page picker. Accepted.
  - The title clamp's rem term (WCAG 1.4.4). Applied as `clamp(2.25rem, calc(0.75rem + 7.5vw), var(--size-8))`: 36 px at
    320 px, 48 px at 480 px, and `--size-8` from 640 px. It is amended into the title commit.
  - Details stays hidden while the viewer is in error. The owner's original decision is kept.
  - The narrow-rail disclosure stays directly below the project's intro, even where that is past the first screen at
    320 px. Kept.

## Closeout

- Phase 1 (DEV-8085): the boot-time warning `IncomingLinksParentWithoutReader`, in both `validate_with_data` arms, with
  nine fixture projects.
- Phase 2 (DEV-8086): config-language.md and component-library.md say a per-project `style.css` is not supported yet;
  follow-up DEV-8187.
- Phase 3 (DEV-8028 point 2): the page title has a fluid size (36px at 320px) and hyphenates.
- Phase 4 (DEV-8028 point 1): at ≤860px the contents rail is a closed disclosure above the reader.
- Phase 5 (DEV-8028 point 3): Left/Right turn chapters in the contents layout, with a compact head pager and keycaps.
- Phase 6 (DEV-8028 point 4): a failed image shows a message with Try again on the stage, the bar is never clipped,
  and a failed thumbnail is a "No image" tile.
- Verified: `just check`, `just test`, `just test-e2e-cpe` (190 passed), and a local check on Alice (0854).
- Owner decisions: every open entry is answered (see `## Owner decisions`). The title clamp gained a rem term.
- Deferred: the ARCH-MAP.md fingerprint for `areas/access/cpe` (`/dune:dune-map update`); a screen-reader check of the
  head pager count and the duplicate prev/next names; Left/Right inside the open narrow list turning the chapter (D8);
  focus after a viewer error when a bar control had focus; the reader's `.record__title` at 42px below 420px;
  the "No image" label overflowing its tile in fr/it.
