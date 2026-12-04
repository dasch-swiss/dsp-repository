# Execution Journal Archive: 01-feat-cpe-offline-page-and-404-caching-plan

## Phase 1

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 1.1 | dsp-repository | areas/access/cpe/components/src/chrome.rs, areas/access/cpe/web/src/page.rs (+ snapshots), areas/access/cpe/server/src/{unavailable,router,activation,lib}.rs, docs/adr/0007-*, docs/src/cpe/architecture.md, areas/access/cpe/CONTEXT.md | — | every Phase 1 checkbox but the Phase review one (decision 2026-12-04 #5: one commit) | a failed project answers 503 with the designed bare-chrome page in a built-in language, no reflection; pre-activation 503 stays plain; just test green | plan § Proposed Solution / DEV-8027 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | 213c8ff3 | offline page in bare chrome (render_unavailable_site, 3 ChromeMsg, site_page title arg, unavailable::response_with, fallback reads prefs first), tests + snapshots en/fr, ADR-0007/architecture/CONTEXT | none |
| 1-review-1 | dsp-repository | complete | 2b4bce3a (amended into 1.1's commit) | review round 1: document_head and skip-link docs name the offline page and limit the no-file exception to the pre-activation 503; render_unavailable_site doc reworded; pre-activation test asserts no `_static` reference | none |

## Phase 2

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 2.1 | dsp-repository | areas/access/cpe/server/src/request.rs, activation.rs, docs/src/cpe/operations.md, docs/src/cpe/architecture.md, docs/adr/0007-* | — | Phase 2 items 1-8 (all but Phase review) | layer in load_all innermost; unit + activated-CPE tests green; docs say every 404 carries no-store; one fix(cpe) commit | plan Phase 2 + Proposed Solution DEV-8028 point 5 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 2.1 | dsp-repository | done | e61ca0b9 | request::no_store_on_not_found map_response layer over router::build in load_all; unit tests + 7 activated-CPE 404 sites (fallback, page, _sort, _assets, base/project _static, viewer) proven to fail without the layer; docs + ADR-0007 say every 404 of CPE | — |

## Phase 3

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 3.1 | dsp-incubator | cpe/docs/adr/0013-new-projects-are-prototyped-against-a-vendored-monorepo-cpe.md, cpe/docs/adr/README.md, cpe/CLAUDE.md | — | Phase 3: branch, status line, README row, cpe/CLAUDE.md, grep Proposed, commit | status Accepted (2026-12-04) in record, index and cpe/CLAUDE.md; grep Proposed finds only the history clause and amendment ~276 | plan Proposed Solution "DEV-7802 (dsp-incubator)" | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 3.1 | dsp-incubator | done | 3721a084 | ADR-0013 status Accepted (2026-12-04) in record, README index and cpe/CLAUDE.md; amendment sentence ~276 kept | — |
