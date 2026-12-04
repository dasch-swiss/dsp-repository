# Execution Journal Archive: 01-fix-cpe-reader-follow-ups-plan

## Phase 1

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 1.1 | dsp-repository | core/src/diagnostic.rs, core/src/validate.rs, core/src/validate/facts.rs, store/src/query.rs, components/src/component/links.rs, web/tests/validation.rs, web/tests/projects/{broken,good}-incoming-links-*/, docs/src/cpe/config-language.md | — | all Phase 1 checkboxes but the Phase review (tests, fixtures, fact, query, kind, both arms, links.rs doc, docs, `just test`, `just validate-cpe`, one commit) | new warning fires in both arms for the broken fixtures and not for the good ones; Incunabula validates with no new warning | plan § "Phase 1 — DEV-8085"; core/src/validate.rs validate_with_data; owner: docs/src/cpe/config-language.md | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | 84bc412a | IncomingLinksParentWithoutReader warning in both arms, compound_parent_classes_of fact and query, 8 fixtures, docs | none |
| 1.2 | dsp-repository | complete | d75e490b (amended into 1.1's commit) | review fix round 1: back-pointers at incoming_links / incoming_row_href / page_class_binding, BoundDetailPage simplified, raw twin of the with-reader fixture, docs pointer to *Validation surface (boot-time)* | none |

## Phase 2

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 2.1 | dsp-repository | docs/src/cpe/config-language.md | — | Phase 2 items 1-4 | Out-of-scope bullet states theme {} only, stylesheet not supported yet, four prerequisites, DEV-8187; no other claim; just check green | config-language.md "Out of scope for v1" | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 2.1 | dsp-repository | done | 700f6885 | config-language.md "Per-page CSS" bullet: theme {} only, stylesheet not supported yet, four prerequisites, DEV-8187; grep found no other claim; just check + mdbook build green | — |

## Phase 3

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 3.1 | dsp-repository | components/style/{editorial,grid,record}.css, web-e2e-tests/tests/title.spec.ts | — | Phase 3 all but Phase review | title.spec.ts passes filtered: 36 px at 320, 60 px at 1280, hyphens auto, no sideways scroll; plain .record__title 36 px at 320; just test, just lint-e2e, just check pass | plan "### Phase 3 — title", D6 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 3.1 | dsp-repository | done | 42d4d384 | `.editorial h1` and `.record__title` fluid `clamp(2.25rem, 10vw, 3.75rem)` + `hyphens: auto`; `hyphens: auto` on `.cv-member__title`, `.cv-compound-head__title`; new `title.spec.ts` (setContent), red on the old CSS, 8/8 green | — |
| 3.2 | dsp-repository | done | e586cf2a | review fix round 1 (fixup of 42d4d384): dropped the no-op `hyphens: auto` on three record.css titles and grid.css's `.editorial h1` override (shell.css's `h1, h2, h3` rule hyphenates them); clamp ceiling `var(--size-8)`; two comments corrected; spec guards empty line boxes, waits for fonts, adds 480px = 48px | — |

## Phase 4

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 4.1 | dsp-repository | components/src/component/compound_viewer.rs (+6 rail snapshots), components/style/record.css, public/cpe.js, web-e2e-tests/tests/rail-layout.spec.ts, docs/src/cpe/component-library.md (all under areas/access/cpe but the doc) | — | all Phase 4 checkboxes but Phase review (one commit per phase, owner) | ≤860px closed disclosure above reader, desktop rail unchanged, pageKey excludes .pk only; just test, lint-e2e, filtered rail-layout pass | plan § Phase 4 — rail disclosure; D1, D8 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 4.1 | dsp-repository | done | b6f093b2 | narrow rail is a closed `details.cv-toc__disclosure` (summary only, list its next sibling) above the reader in both layouts; record.css hides it above 860px; pageKey excludes `.pk` only; 6 rail snapshots; rail-layout.spec.ts order + tab cases (canary: 9 fail on the old CSS); docs | — |
| 4.2 | dsp-repository | done | 2d89e6ad (amends b6f093b2, owner: one commit per phase) | review round 1: record.css comment cut to the keep-the-list-outside rule (simplicity W); member-container reader bound to a `let` before `rail()` so maudfmt formats it (maud-datastar W); config-language.md `index="rail"` and component-library.md / rail-layout.spec.ts header wording (consistency S) | — |
| 4.3 | dsp-repository | done | 1255fbc7 (amends 2d89e6ad) | review round 2 (re-review of round 1): record.css comment restores the order rule (WCAG 1.3.2/2.4.3, no `order`) and the gap-on-the-reader rule (consistency W); rail-layout.spec.ts header and the two doc lines rewrapped | — |

### Settled side findings
- [settled] Phase 4: no e2e covers that a chapter swap brings the narrow disclosure back closed (dune DUNE-003, ivan, maud-datastar, reference). Verified by reading `public/vendor/datastar.js`: the morph removes every attribute the new element lacks unless preserved, so `open` goes. A test needs the same-origin `page.route` page with `cpe.js` and DataStar (plan D7), which Phase 5 builds; one step there (open, turn, expect closed) would pin it. It also departs knowingly from areas/access/cpe/CLAUDE.md's "swapped region derives its state from the data": the state is closed by design.
  settled: 2026-12-04, contents-keys.spec.ts opens the 320px disclosure, turns with ArrowRight and expects it closed after the swap, commit c149d9d4

## Phase 5

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 5.1 | dsp-repository | areas/access/cpe/components/src/component/compound_viewer.rs, areas/access/cpe/components/style/media.css, components snapshots, cpe-web page snapshots, areas/access/cpe/web-e2e-tests/tests/contents-keys.spec.ts, docs/src/cpe/component-library.md | — | Phase 5 all but the Phase review box | contents root keydown; rel + aria-keyshortcuts + keycaps; head pager; CSS; snapshots; e2e; docs; just test, lint-e2e, filtered e2e green; one feat(cpe) commit (owner: one commit per phase) | plan #### Phase 5 and ### Phase 5 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 5.1 | dsp-repository | done | 1c3d79ea | contents root keydown; rel + aria-keyshortcuts + keycaps on both contents pagers and the pages row; `.pg--head` pager between eyebrow and title; media.css keycaps; snapshot `contents_collapsed`; contents-keys.spec.ts (incl. the disclosure closing after a swap); docs | — |
| 5.2 | dsp-repository | done | 4220732d | review fix round 1, amended into the phase commit (1c3d79ea is now 4220732d, owner: one commit per phase): `PAGES_KEYS_EXPR` renamed `READER_KEYS_EXPR` (cpe.js header too) and its ADR citation scoped to the pages reader; `CvRoot` replaces the layout + keys pair; `PagerRole` replaces `rel: bool`; `Step` used in `render_reader_pager`; one-rel-per-article test over every layout and index mode; doc wording (module doc, test docs, media.css); e2e: settle-and-recheck on refusals, retitled nojs case, snapshot tests the specs serve say so, `tests/support/markup.ts` shared by three specs | — |
| 5.3 | dsp-repository | done | c149d9d4 | review fix round 2, amended into the phase commit (4220732d is now c149d9d4): `expectSettled` only where a key is refused (simplicity re-review); `PagerRole::Main` doc names the `pages` row as the other `rel` writer (dune DUNE-001). Gate after the round: just check, just test (102 pass), CPE lint-e2e lines, contents-keys/book/rail-layout/title specs (138 pass, 26 nojs skips) | — |

## Phase 6

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 6.1 | dsp-repository | image-viewer/assets/image-viewer.js, image-viewer/README.md, image-viewer/src/lib.rs, components/src/component/media.rs, components/src/chrome.rs, components/style/media.css, public/cpe.js, CLAUDE.md, docs/src/cpe/component-library.md, snapshots, web-e2e-tests/tests/viewer-error.spec.ts | — | Phase 6 all but Phase review | unit tests, snapshots, viewer-error.spec.ts and affected specs pass; just test, just lint-e2e | plan Phase 6 (Proposed Solution + checklist) | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 6.1 | dsp-repository | done | 13f71fc5 | stage message + status region, controls hidden in error, crate retry/viewer-opened/host marks/paging after failure, canvas floor 0, no-image thumbnails, strings, viewer-error.spec.ts | — |
| 6.1-r1 | dsp-repository | done | 4d7dc4a6 (amends 13f71fc5, owner rule) | review round 1: sequence opens on the pending page via OSD `initialPage`; `open-failed` gen guard; `.rv__fail` safe center + overflow; `viewerRetry` optional chaining; render.rs asserts `retry(`, `viewer-opened`, host marks; spec asserts a new request per retry and no page-1 fetch, try/finally datastar route, all held routes fulfilled; doc comment above `#[test]`; JS header, CSS and THUMB comments trimmed | — |
| 6.1-r2 | dsp-repository | done | c98b5b73 (amends 4d7dc4a6, owner rule) | review round 2: `_initOsd` reads the pending page in one flow and always clears it; `goToPage`, `_tryApplyPendingPage` and `_onOpen` comments no longer say the `page` attribute turns after open; `.rv__fail` pointer-events note restored | — |

### Settled side findings
- [settled] Phase 6: `retry()` on a sequence rebuilds the viewer, which opens page 1 and then turns to the failed page; `viewer-opened` fires for page 1 too, so the controls show briefly before the turn (and hide again if it fails again). OSD's `initialPage` option would open the failed page directly.
  settled: 2026-12-04, the sequence opens on the pending page through `initialPage`, commit 4d7dc4a6
