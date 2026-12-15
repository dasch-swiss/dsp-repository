# Execution Journal Archive: 01-feat-review-values-as-text-plan

## Phase 1

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-----------|------------|------------|------------|---------|----------|
| 1.1 | dsp-repository | web/src/form/widgets.rs, web/src/entity/mod.rs, review snapshots | — | "Add the shape-dispatched read-only renderer", "Fold legal_info_display", "organisation's address", "Replace count_summary with the structural fallback", widgets.rs unit tests (fallback, per-shape, javascript:) | every Shape renders text; no "N entries"; count_summary gone | widgets.rs § value_markup/legal_info_display; entity/mod.rs § Precedence, ADDRESS_MEMBERS | — |
| 1.2 | dsp-repository | web/src/form/widgets.rs, web/src/entity/mod.rs | 1.1 | "Thread the agent scope into stated, stated_row and value_display through Rows" | locked/accepted fields name agents (Proposed) | widgets.rs § field_row/stated; entity/mod.rs § entity_field_row/address_group | — |
| 1.3 | dsp-repository | web/src/pages/review.rs, review snapshots | 1.1 | "Render the top-level accessRights member … label the review row Access rights", "Use the renderer on the review page", review unit tests (entity members; accessRights) | review rows and entity member rows render text with Published precedence; accessRights row labelled "Access rights" | review.rs § row_values/submitted_side/submitted_original/entity_member_row/entity_rows_section | — |
| 1.4 | dsp-repository | web/src/pages/section.rs, web/src/form/widgets.rs | 1.3 | "Use the renderer in the depositor's Values RDU changed before deciding list", section.rs unit test | substituted contact point named, not its id; value_markup deleted | section.rs § round_details/review_round/persistent_box | — |
| 1.5 | dsp-repository | web/tests/depositor_vocabulary.rs | 1.2 | "Extend web/tests/depositor_vocabulary.rs with a section rendered locked" | no person-NNN/organization-NNN in locked section text | depositor_vocabulary.rs § every_form_section_a_depositor_sees… | — |
| 1.6 | dsp-repository | docs/src/editor/project-form.md, docs/src/editor/review.md | 1.4 | "Update docs/src/editor/project-form.md … and docs/src/editor/review.md" | docs describe read-side rendering as built | docs/src/editor § entry count line | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | 06390dd1 | shape-dispatched read_only_value with structural fallback; legalInfo/accessRights/address cases; count_summary deleted; has_value public | none |
| 1.2 | dsp-repository | complete | fbb3ef4a | stated/stated_row take Rows, so locked and accepted fields name agents (Proposed) | none |
| 1.3 | dsp-repository | complete | 553678fd | review rows and entity member rows read through the renderer (Published precedence), row labels carry ids, accessRights row labelled Access rights | none |
| 1.4 | dsp-repository | complete | 4255ccff | round box substitutions read through the renderer with the section scope (Proposed); value_markup deleted | none |
| 1.5 | dsp-repository | complete | 920eea9d | depositor vocabulary test renders the contributors section locked; agents named, no person-/organization- ids | none |
| 1.6 | dsp-repository | complete | 29c98596 | review.md "Values are read as text"; project-form.md drops the entry-count line | none |
| 1-review-1a | dsp-repository | complete | b1ed5913 | review fix: grant/reference/contributor placeholders no longer hide or print data; names paired per entry; AgentKind->ProposalKind From impl | none |
| 1-review-1b | dsp-repository | complete | f64f31b4 | review fix: each review value named by row label + column caption; links in struck published values keep colour and strike; EntityMember | none |
| 1-review-1c | dsp-repository | complete | 01fa8a14, 5bab9f08 | review fix: vocabulary test comment names the test; review.md states caption naming | none |
| 1-review-2a | dsp-repository | complete | 8b395a97 | review fix: placeholder funders filtered; Reading.label_id renamed labelled_by; review value naming in one read_value with caption consts (spans review.rs/section.rs for the rename) | none |
| 1-review-2b | dsp-repository | complete | 91428600 | review fix: vocabulary test comment no longer names the other test | none |

## Phase 2

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-----------|------------|------------|------------|---------|----------|
| 2.1 | dsp-repository | web/src/pages/review.rs, its review_diff*.snap | — | "submitted_side ... Edit details"; "What the depositor submitted sr-only label"; "open on format finding, data-preserve-attr otherwise"; unit tests: closed details names field, finding opens it, reverted/unchanged no disclosure | Submitted value is text; editor behind a per-row Edit disclosure; tests green | review.rs § submitted_side/editor; widgets.rs § roles_section (preserve-attr pattern) | — |
| 2.2 | dsp-repository | web/src/pages/review.rs, handlers/review.rs (test), review_diff*.snap | 2.1 | "collapse Published in row_values"; "collapse in entity_member_row for New"; unit test unpublished/published caption; "re-accept review_diff* snapshots" | One column captioned Submitted/Proposed where nothing is published | review.rs § row_values, entity_member_row, unpublished_banner doc | — |
| 2.3 | dsp-repository | web-e2e-tests/tests/review-*.spec.ts, support/review.ts, other specs editing in place | 2.1 | "update E2E specs to open Edit first"; E2E add row keeps disclosure open; E2E edit name, save, reload closed; E2E keyboard path | Review E2E specs touched pass on EDITOR_E2E_PORT=4191 | web-e2e-tests/tests/support/review.ts | — |
| 2.4 | dsp-repository | docs/src/editor/review.md | 2.1, 2.2 | "update docs/src/editor/review.md"; "Run bazel test //areas/deposit/editor/..." | Docs describe Edit disclosure and collapsed column | docs/src/editor/review.md | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 2.1 | dsp-repository | done | 184e705f | Submitted column reads the outgoing value as text; editor behind a per-row Edit <details> (open on a format finding, else data-preserve-attr), sr-only field label on both disclosures; 4 unit tests; review_diff* snapshots re-accepted | — |
| 2.2 | dsp-repository | done | ffadc083 | Published column collapses for an unpublished project (Submitted alone) and a New entity proposal (Proposed alone); unit test on the caption; review_diff_unpublished re-accepted | — |
| 2.3 | dsp-repository | done | 955c0287 | E2E: openEdit helper; review-decisions and review-row-controls open Edit first; Add keeps the disclosure open (canary: fails without preserve-attr), edited Name reads as text and starts closed on reload, keyboard path; both specs pass on port 4191; other review specs need no change | — |
| 2.4 | dsp-repository | done | 2aee8b96 | review.md: Edit disclosure (forced open on a finding, preserved otherwise, closed still posts) and the collapsed column for unpublished projects and New proposals; bazel test //areas/deposit/editor/... green | — |
| 2-review-1a | dsp-repository | done | ddfe54c1 | fixup of 2.1: editor()'s Option is the one Edit gate (ReviewRow::editable removed); disclosure id review-{field}-edit; test over every editable field's editor for validity constraints (found and accepted the year's pattern/maxlength) | — |
| 2-review-1b | dsp-repository | done | efd865a8 | fixup of 2.2: two comments (core/src/review.rs, handler test) no longer cite a "Not published yet" column; column test renamed, grid-class assertion dropped | — |
| 2-review-1c | dsp-repository | done | d84c879e | fixup of 2.3: E2E locate the disclosure by id (editDisclosure), no summary-text regex; redundant toBeHidden dropped; both specs pass on 4191 | — |

## Phase 3

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-----------|------------|------------|------------|---------|----------|
| 3.1 | dsp-repository | core/src/form/registry.rs | — | needed_before_publication | method true exactly for url, typeOfData, dataLanguage, contactPoint; test pins them | plan Phase 3 item 2 | — |
| 3.2 | dsp-repository | web/src/handlers/review.rs, core/src/review.rs | — | review_rows appends; approval handler test; core module docs | every registry top-level member without a diff row gets an unchanged row in SECTIONS order; approve succeeds with Contact point empty | plan Phase 3 items 3, 11, 13 | — |
| 3.3 | dsp-repository | web/src/pages/review.rs (+ snapshots), web/src/handlers/review.rs tests, core/src/form/obligation.rs, web/src/form/widgets.rs | 3.1, 3.2 | has_value doc; empty row label/pill/Not set/badge; visible; changes-nothing note; unit tests | empty rows render tier pill + Not set, flagged rows show the Warning badge in both filters, counts unchanged | plan Phase 3 items 1, 4-10 | — |
| 3.4 | dsp-repository | docs/src/editor/review.md | 3.3 | review.md; bazel test run | doc describes empty rows and the flag; bazel test //areas/deposit/editor/... green | plan Phase 3 items 12, 14 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 3.1 | dsp-repository | done | fceada02 | `Field::needed_before_publication` reads the hint case-insensitively; test pins url, typeOfData, dataLanguage, contactPoint | — |
| 3.2 | dsp-repository | done | 5e2c6db1 | `review_rows` appends an unchanged row per registry top-level member no diff row holds, SECTIONS order; handler test approves with Contact point empty; core review module docs corrected | — |
| 3.3 | dsp-repository | done | 7af732e9 | empty review rows show the tier pill and Not set, the four publication fields a Warning badge and in the changed-only view; changes-nothing note keyed on changed(); `widgets::member_field`; has_value doc (public since 06390dd1) names the review rows | — |
| 3.4 | dsp-repository | done | 374bcf16 | review.md: "Empty fields have rows" section | — |
| 3-review-1a | dsp-repository | done | 6aeb4e12 | fixup 3.1: pin test's message names the hint/constant coupling (dune DUNE-004) | — |
| 3-review-1b | dsp-repository | done | b8fb889a | fixup 3.3: tier pill outside the aria-labelledby label (a11y), flag badge before row state, ReviewRow::absent + member_field (dune), Filter docs, handler tests for dedup, dotted accessRights, anchored flag | — |
| 3-review-1c | dsp-repository | done | 67c7956f | fixup 3.4: review.md wording; CONTEXT.md tells the publication flag apart from Obligation (dune DUNE-003) | — |
