---
plan: docs/specs/2026-11-19-datei-integration/01-feat-datei-integration-plan.md
target_repo: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-incubator
base_commit: 788e8147270ea719434add8576377d730a367738
branch: feat/dev-7549-datei-reads-files-by-name
started: 2026-11-19
problem: >
  The Keller edition must be served by DaTEI from dsp-repository on stage, not by the
  incubator's showcase. DaTEI today reads a project's files through a port keyed by content
  hash, ships a prebuilt snapshot and activates before the bind, each in conflict with
  dsp-repository's rules (ADR-0003, ADR-0008, ADR-0009, ADR-0012). Phase 0 changes the
  incubator so that DaTEI reads a project's files by stored name, through its file layout and
  an optional manifest written by the VRE bridge, with advisory hashes.
symptoms:
status: in-progress
autonomy: decide
---

# Execution Journal: 01-feat-datei-integration-plan

## Repos

| repo | base_commit | branch | merge_strategy | status | pr |
|------|-------------|--------|----------------|--------|----|
| dsp-incubator | 788e8147 | feat/dev-7549-datei-reads-files-by-name | squash | shipped | dasch-swiss/dsp-incubator#624 |
| dsp-incubator (0b) | 5068f05a | feat/dev-7549-datei-reads-by-logical-path | squash | shipped | dasch-swiss/dsp-incubator#676 (merged as dfa37550) |
| dsp-repository | 7d5eae08 | docs/dev-7934-datei-integration-adrs | rebase | shipped | dasch-swiss/dsp-repository#609 |
| dsp-repository (revision) | 30e4b16b | docs/datei-integration-plan-update | rebase | in-progress | dasch-swiss/dsp-repository#667 |
| dsp-repository (1b) | f2345240 | docs/datei-integration-1b, stacked on the revision branch | rebase | in-progress | dasch-swiss/dsp-repository#668 |
| dsp-repository (2) | 34467d2e | feat/datei-integration-2, stacked on 1b | rebase | in-progress | dasch-swiss/dsp-repository#669 |
| dsp-repository (3) | 9390d065 | feat/datei-integration-3, stacked on 2 | rebase | in-progress | dasch-swiss/dsp-repository#670 |
| dsp-incubator (3b) | dfa37550 | feat/dev-7937-datei-vendored | squash | in-progress (draft, pin provisional) | dasch-swiss/dsp-incubator#678 |
| dsp-repository (4) | 2a7dced3 | feat/datei-integration-4, stacked on 3 | rebase | in-progress | dasch-swiss/dsp-repository#673 |
| dsp-repository (5) | 3e1a9b9e | feat/datei-integration-5, stacked on 4 | rebase | in-progress | — |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|-------------------|
| 0 | reviewed | dsp-incubator@788e8147 | 2 |
| 1 | reviewed | dsp-repository@22ecfbec | 2 |
| 0b | reviewed | dsp-incubator@5068f05a | 1 |
| 1b | reviewed | dsp-repository@f2345240 | 2 |
| 2 | reviewed | dsp-repository@34467d2e (copied from dsp-incubator@dfa37550) | 2 |
| 3 | reviewed | dsp-repository@9390d065 | 2 |
| 3b | reviewed | dsp-incubator@dfa37550 (vendors dsp-repository@2a7dced3) | 2 |
| 4 | reviewed | dsp-repository@2a7dced3 | 2 |
| 5 | reviewed | dsp-repository@3e1a9b9e | 2 |

## Archived phases

- Phase 0: 8 chunks, ids 0.1 to 0.8, highest number 0.8, in 01-feat-datei-integration-plan-journal-archive.md
- Phase 1: 9 chunks, ids 1.1 to 1-review-2, highest number 1.7, in 01-feat-datei-integration-plan-journal-archive.md

## Chunk queue

Paths are relative to `da-tei/crates/` in dsp-incubator.

Phase 1: paths are relative to the dsp-repository root.

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 1b.1 | dsp-repository | docs/adr/0009-*.md, docs/adr/0012-*.md, docs/adr/0004-*.md (DaTEI Not-yet line only), areas/deposit/docs/adr/0005-*.md, areas/access/CONTEXT.md, areas/access/datei/CONTEXT.md, areas/access/media/CONTEXT.md | — | all Phase 1b checkboxes but `just check` and Phase review | each file says what the Revision (R2-R4, R6, R7, R10-R12, R16) decides; later phases as `Not yet in code` lines; one `docs(docs)` commit whose body records what each ADR said before (merge strategy: one commit per phase; review fixes as `fixup!` commits) | plan § Revision, § Proposed Solution, Phase 1b list | — |
| 1b.2 | dsp-repository | — | 1b.1 | "Run `just check`; it passes" | `just check` and `.github/scripts/check-adr-refs.sh` pass | justfile | — |


Phase 2: paths relative to the dsp-repository root; engine sources from dsp-incubator@dfa37550 `da-tei/crates/`.

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 2.1 | dsp-repository | MODULE.bazel, MODULE.bazel.lock, Cargo.Bazel.lock, justfile, osv-scanner.toml, areas/access/dpe/api-oai/** | — | crate.spec; quick-xml 0.41; musl build | three new crates and every hub alias build for musl; dpe-api-oai tests pass | plan Phase 2 items 1, 2, 4 | — |
| 2.2 | dsp-repository | docs/specs/2026-11-19-datei-integration/01-feat-datei-integration-phase2-placement.md (uncommitted spec state) | 2.1 | placement table (ticked with 2.6) | every engine module (and mixed-module function) assigned by the rules; presenter modules assigned for Phase 3 | plan Phase 2 placement item + known cases | — |
| 2.3 | dsp-repository | areas/access/datei/ports/** | 2.1 | ports crate; fake; contract | std only; fake injects NotFound/Unavailable/panic and replaces files; contract run against the fake | plan Tech. Considerations "Port and errors"; cpe/ports | — |
| 2.4 | dsp-repository | scripts or .github/scripts gate + test, check-capability-deps.sh(+test), justfile | 2.3 | capability-deps web DB ban + store-build role; gate script | negative tests pass in `just check` | plan Lint rules | — |
| 2.5 | dsp-repository | eng.yaml | — | eng.yaml security reviewer | `eng_yaml.py validate` passes | — | — |
| 2.6 | dsp-repository | areas/access/datei/core/** | 2.2, 2.3 | core crate; testonly builder; known cases IrError/view_spec/search_strings/chrome/shortcode | `bazel test //areas/access/datei/core/...` | placement table | — |
| 2.7 | dsp-repository | areas/access/datei/store/** | 2.6 | store crate; ReadModel; mixed-module reads; viewer impl IrDb reads | `bazel test //areas/access/datei/store/...` | placement table | — |
| 2.8 | dsp-repository | areas/access/datei/store-build/** | 2.7 | store-build crate; theme stored; slot relocation writes | `bazel test //areas/access/datei/store-build/...` | placement table; scratch `p2/regen-build.sh`, `tools/{mkpub,adduse,clippyfix,move}.py` | — |
| 2.8b | dsp-repository | areas/access/datei/{core,store,store-build}/src/viewer/** | 2.8 | nav prepare split (R4): reads to store (plain structs), painting to core, store-build's navigation step | Rebuild's step 6 prepares the same `nav_prepared_*` rows (R9 compares them) | engine `viewer/{nav_prepare,dt_printer,render,milestone_stamp,entity_links,relation_facts}.rs`, `render_chunk::{unit_range,cell_link_map}` | 2.8 (R4 part) |
| 2.9 | dsp-repository | areas/access/datei/** tests, compile_data | 2.8 | tests moved; testcorpora list; test count; include_* in compile_data; clippy; check-adr-refs | counts recorded | — | — |
| 2.10 | dsp-repository | areas/access/datei/store-build/tests/** | 2.8 | ADR-0008 twice-rebuild test | dumps equal | — | — |
| 2.11 | dsp-repository | (scratch harness; result in a commit body) | 2.8 | R9 Keller + Bibles comparison | every table equal or difference explained | brief notes (H10 inputs, tablehash.sh) | — |
| 2.12 | dsp-repository | docs/adr/0009-*, docs/adr/0003-* | 2.11 | Not-yet lines; just check; just test; crate list in commit body; git add -N | `just check`, `just test` pass | — | — |

Phase 3: paths relative to the dsp-repository root; presenter and viewer sources from dsp-incubator@dfa37550
(`scratchpad/p2/pin/da-tei/crates/`).

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 3.1 | dsp-repository | shared/datastar/** | — | datastar builders; `shared/datastar` grants web/server | `option_switch`, `scoped_submit` builders, `%0A`/`%0D`, tests; `submit_with_focus` decided against the vendored client | plan Phase 3 "Fragments"; pin `datei-presenter/src/datastar.rs` | — |
| 3.2 | dsp-repository | areas/access/datei/server/tests/golden/** | — | golden crawl | crawl of the pin presenter at `/datei` over the reproduction fixture + theme (tokens, font, logo), identity encoding, fragments with `Datastar-Request`; command in body | pin `serve/reproduction.rs`, `tei-serve` | — |
| 3.3 | dsp-repository | docs/adr/0007-*, areas/access/cpe/BUILD.bazel, cpe/public/vendor/README.md, ARCH-MAP.md | — | ADR-0007 seam rule; shared Datastar client filegroup | filegroup visible to datei/server; old rule text in body | ADR-0007 | — |
| 3.4 | dsp-repository | areas/access/datei/store/src/** | — | store handle type; viewer SQL into store | web-bound viewer code reads only through the handle | pin `viewer/*.rs` | — |
| 3.5 | dsp-repository | areas/access/datei/web/** | 3.1, 3.4 | datei_web crate; @match/@let | Maud only, no axum/tower/rusqlite; builds under Bazel | placement table | — |
| 3.6 | dsp-repository | areas/access/datei/server/** | 3.3, 3.5 | server crate; presenter SQL stays; DATEI_READ_MODEL_DIR; removed routes; _static; theme/logo; prefixes; names port; no compression; robots layer; Unknown 404; router+fallback; meta tag; tei-serve not moved | builds; serves fixture | pin `serve.rs` | — |
| 3.7 | dsp-repository | areas/access/datei/{web,server}/tests/** | 3.6 | presenter tests move; reproduction helper; text tests (type safety, pub items) | one test binary per crate; counts in body | pin `datei-presenter/tests`, p2 `tmove/phase3` | — |
| 3.8 | dsp-repository | areas/access/datei/server/tests/** | 3.2, 3.7 | golden test; hidden/unknown test; theme test; inert test; traversal test | all pass under Bazel | plan Phase 3 tests | — |
| 3.9 | dsp-repository | (scratch; result in an empty commit body) | 3.6 | R9 tei-compare Keller + Bibles | each difference explained | brief Notes | — |
| 3.10 | dsp-repository | docs/adr/0009-*, CONTEXT files | 3.8 | Not-yet lines; just check; just test | both pass | — | — |
| 3.11 | dsp-repository | eng.yaml | 3.6 | eng.yaml server security reviewer | `eng_yaml.py validate` ok; round's last chunk | — | — |
| 3.5b | dsp-repository | areas/access/datei/{web,server}/src/** | 3.6 | datei_web with the presenter's page rendering | the views (search_page, search_url, project_root, base, reading_state, header_links, finder model + page + request, search/help + results + page views, the page shell, edition header and reading page of serve.rs, index and unit_list views, LoadedTheme) in `datei_web::presenter`; handlers, loaders and SQL stay in datei-server; Bazel builds and tests pass | resume notes round 1; placement table (Presenter modules) | 3.5 (views part) |
| 3.5c | dsp-repository | areas/access/datei/web/src/presenter/** | 3.5b | @match/@let | no `@match` on an expression, no `html!` as a call argument; `just fmt` clean | — | — |
| 3.10b | dsp-repository | docs/adr/0009-*, areas/access/datei/CONTEXT.md | 3.5b | Remove the ADR-0009 Not-yet lines | the "pages rendered in datei-server" lines gone; check-adr-refs passes | f42abc55 | — |
| 3.7b | dsp-repository | areas/access/datei/{web,server}/tests/** | 3.5b | presenter tests move | incubator `datei-presenter/tests` + `p2/tmove/phase3` in one test binary per crate; counts in body | resume notes (3) | — |
| 3.7c | dsp-repository | areas/access/datei/server/{BUILD.bazel,tools/**} | 3.5b | tei-compare testonly | `rust_binary` testonly over `datei_server_reproduction`; builds | pin `bin/tei-compare.rs` | — |
| 3.8c | dsp-repository | areas/access/datei/server/tests/** | 3.7b | theme test; inert test | theme break / font outside catalog / no theme; deposited script, on*, javascript: inert | plan Phase 3 tests | — |
| 3.12 | dsp-repository | — | all | just check; just test | both pass | — | — |

Phase 3b: paths relative to the dsp-incubator root; vendors dsp-repository@2a7dced3 (provisional pin, Phase 3 PR tip; re-pin to the merge commit when the stack lands).

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 3b.1 | dsp-incubator | cpe/tools/vendor.sh, cpe/vendor/README.md, cpe/justfile | — | manifests owned (tool part) | copy keeps the incubator's Cargo.toml files, never requires one at the pin; diff ignores Cargo.toml; tool takes a prototype directory so da-tei uses it; self-test cases for both; `just cpe vendor-selftest` + `vendor-diff` pass | plan Phase 3b item 1 | — |
| 3b.2 | dsp-incubator | da-tei/vendor/**, da-tei/Cargo.toml, da-tei/Cargo.lock, da-tei/justfile, da-tei/crates/** | 3b.1 | DaTEI vendored; engine+presenter deleted; configurator and test-support on vendored crates; incubator-owned crate on top; testcorpora tests; fmt/lint own crates | `just da-tei ci` passes | plan items 3-8 | — |
| 3b.3 | dsp-incubator | da-tei/Dockerfile*, .github/workflows/da-tei-presenter.yml, da-tei/justfile | 3b.2 | presenter showcase decision | showcase image builds or stays pinned, stated | brief Notes | — |
| 3b.4 | dsp-incubator | cpe/vendor/**, cpe/Cargo.toml, cpe/Cargo.lock, cpe/bin/** | 3b.1 | CPE refreshed to a current pin (manifests follow MODULE.bazel + BUILD) | `just cpe ci` passes | plan item 1 | — |
| 3b.5 | dsp-incubator | cpe/docs/adr/0013-*.md, cpe/vendor/README.md | 3b.2, 3b.4 | ADR-0013 | manifests live in the incubator; DaTEI vendored with the same tool | plan item 2 | — |
| 3b.6 | dsp-incubator | da-tei/CLAUDE.md, da-tei/docs/architecture/** | 3b.2 | docs describe vendored crates | where engine changes are made | plan item 10 | — |
| 3b.7 | dsp-incubator | (scratch; result in journal + commit body of an empty commit) | 3b.2 | read-model check | Keller + Bibles tables equal vs pre-vendoring build | plan item 9 | — |

Phase 4: paths relative to the dsp-repository root (worktree datei-4), on feat/datei-integration-4.

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 4.1 | dsp-repository | areas/access/datei/store-build/src/rebuild.rs, store-build/tests/** | — | Rebuild cancellation check; write-failure test seam | cancelled between steps/files returns `Cancelled`; injected write failure fails the step with SQLite's own error; store-build tests pass | store-build/src/rebuild.rs § rebuild | — |
| 4.2 | dsp-repository | — (5efb7fdd) | — | IrDb finishes a model; read-only pool flags | `IrDb::finish` + `a_finished_model_leaves_no_log_beside_it`; `ReadModel::open` mode=ro/immutable/query_only/mmap/pool size/timeout, missing file an error | store/src/ir/{db,readonly}.rs | — |
| 4.3 | dsp-repository | areas/access/datei/server/src/{lib,serve,serve/gate,serve/theme,unavailable}.rs, tests/support/** | — | Datei::new; project state; gate 503 | `Discovery`/`ProjectState` under one RwLock; gate answers 503 (Retry-After 30, no-store, robots when hidden) before discovery and for pending/failed; existing tests green | server/src/serve.rs § ServeState, gate.rs | — |
| 4.4 | dsp-repository | areas/access/datei/server/src/activation.rs, lib.rs, BUILD.bazel | 4.1, 4.3 | activate; dir probe; discovery; cleanup; per project; building/finish/fsync/rename; catch_unwind; marker; shutdown; loader; logs | `Datei::activate` builds every listed project into `<SC>.sqlite` and swaps it in | plan § Technical Considerations (Read model on disk, Start-up and the marker, Per-project state) | — |
| 4.5 | dsp-repository | areas/access/datei/server/tests/activation*.rs, tests/main.rs, BUILD.bazel | 4.4 | every Phase 4 `Test:` item; interact panic 500 | all pass under Bazel | plan Phase 4 tests | — |
| 4.6 | dsp-repository | docs/adr/0009-*, areas/access/datei/CONTEXT.md, areas/access/CONTEXT.md | 4.4 | (ADR-0009 Not-yet line, ticked earlier but still present) | Phase 4's Not-yet lines gone; check-adr-refs passes | — | — |
| 4.7 | dsp-repository | — | all | just check; just test | both pass | — | — |
| 4.8 | dsp-repository | areas/access/datei/server/**, store/src/ir/readonly.rs | 4.1 | the checkboxes of 4.3, 4.4 and 4.5 | one commit: the state alone left dead code (strict clippy) | as 4.3-4.5 | 4.3, 4.4, 4.5 |

Phase 5: paths relative to the dsp-repository root (worktree datei-5), on feat/datei-integration-5.

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 5.1 | dsp-repository | areas/access/media/store/** | — | media-store adapter (projects, project, FileSource, refusals); media/store BUILD; three media-store tests | contract passes incl. pin; manifest cases; projects() cases; `bazel test //areas/access/media/store/...` | media/CONTEXT.md *Serve DaTEI*; vre-bridge core datei.rs manifest_bytes | — |
| 5.2 | dsp-repository | areas/deposit/vre-bridge/core/src/datei.rs | — | vre-bridge datei.rs module comment | comment only | — | — |
| 5.3 | dsp-repository | areas/access/dpe/store/**, areas/access/dpe/server/{src/lib.rs,BUILD.bazel}, areas/access/datei/ports/{BUILD.bazel,fake/contract.rs} | — | dpe_store (minus ARCH-MAP, 5.10) | name contract passes | dpe-core project_repository.rs | — |
| 5.4 | dsp-repository | areas/access/server/{src/serve.rs,BUILD.bazel}, MODULE.bazel (+locks) | — | CompressionLayer | DPE/CPE page compressed and not; fonts excluded | serve.rs assemble | — |
| 5.5 | dsp-repository | areas/access/server/** | 5.3, 5.4 | mount at DATEI_BASE; separate catch_unwind; base refusal; span names; `/datei` literal test; DaTEI 404 test; activation/shutdown; activation tests; held-activation test | `bazel test //areas/access/server/...` | serve.rs app/assemble/mount_cpe/activate_in_background | — |
| 5.6 | dsp-repository | areas/access/server/src/serve.rs | 5.5 | hidden robots test; theme/logo/fonts headers test; DaTEI compressed | tests pass | — | — |
| 5.7 | dsp-repository | justfile, areas/access/datei/server/** (fixture writer), serve.rs | 5.1, 5.5 | just recipe; bridge-layout same-page test | recipe serves; test passes | datei_server_testing reproduction | — |
| 5.8 | dsp-repository | areas/access/media/CONTEXT.md, areas/access/CONTEXT.md, areas/access/datei/CONTEXT.md, docs/adr/0003-*, docs/adr/0009-*, docs/src/datei/operations.md, docs/src/SUMMARY.md, docs/src/repo_structure.md, areas/access/server/CLAUDE.md | 5.1-5.7 | media CONTEXT; operations.md; repo_structure; access CONTEXT; ADR lines | check-adr-refs passes | — | — |
| 5.9 | dsp-repository | ARCH-MAP.md | 5.8 | ARCH-MAP (dune-map) | dune-map refresh | dune:dune-map | — |
| 5.10 | dsp-repository | (scratch; numbers into journal + operations.md) | 5.5 | Measure | numbers recorded | brief inputs | — |
| 5.11 | dsp-repository | — | all | just check; just test | both pass | — | — |

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1b.1 | dsp-repository | done | 5045930b | ADR-0009, ADR-0012, ADR-0004 (DaTEI Not-yet line), areas/deposit ADR-0005, access/datei/media CONTEXT rewritten for R2-R4, R6, R7, R10-R12, R16; `dpe-store` named as Not yet in `access/CONTEXT.md`'s DPE crate list, ADR-0003 untouched (it lists no crates per capability) | ADR-0003 sub-item split off, left for the session |
| 1b.2 | dsp-repository | done | 5045930b | `just check` (in `nix develop`; maudfmt is not on PATH outside it) and `check-adr-refs.sh` pass | — |
| 1b-review-1 | dsp-repository | done | 3feb0a80 (fixup!) | review fixes: access/CONTEXT summary names both ports; media Reserved names scoped to Stored names; vre-bridge/CONTEXT calls the File manifest `media`'s; ADR-0009 Not-yet line for theme routes and the Unknown project 404; end-to-end deviation's end reworded | — |
| 1b-review-2 | dsp-repository | done | aeef3770 (fixup!) | re-review fixes: ADR-0009 Not-yet line split one per gap; media Reserved name entry never constrains a Logical path; access/CONTEXT names the unbuilt adapters once. Cap reached; `check-adr-refs.sh` re-run, full `just check` last run on 5045930b (docs-only fixups) | — |
| 2.1 | dsp-repository | done | e57d1140 | crate specs for the engine (lightningcss without default features: rkyv advisory), rusqlite hooks+cache, quick-xml 0.41+serialize; repin; musl build of the 3 new crates and every hub alias; dpe-api-oai tests pass unchanged | quick-xml ignores kept (deviation) |
| 2.3 | dsp-repository | done | 51db59c0 | datei-ports (DateiFiles, FileSource, ProjectNames, Shortcode, LogicalPath, PortError) + testonly datei_ports_fake (fake, contract::check); canary: listing filter removed fails the contract | — |
| 2.4a | dsp-repository | done | c7da9d48 | check-capability-deps: database crates banned in every web role (all existing pass); store-build role with store rules; 3 test cases. The fs/Command/Connection::open gate script waits for the crates it scans (2.8) | — |
| 2.6 | dsp-repository | done | c822818f | datei-core: pure modules + pure halves of mixed ir modules; CoreError; Gap SQL impls dropped; ProjectFiles over Box<dyn FileSource>; json_schema keys sorted (serde_json preserve_order); datei_core_testing ProjectBuilder; 615 unit tests pass. Integration tests not yet moved | IrError known case half done (store side pending) |
| 2.7 | dsp-repository | done | 5efb7fdd | datei-store: IrDb (+ `finish`), ReadModel (renamed ReadOnlyDb; `query_only`; `ReadPanicked`/`ReadCancelled`), every read module/half, slot_render reads; From<CoreError> by variant name; `get_gap`; `logical_path_serde` in core; 87 unit tests. The "handle type for datei-web" is not built (Phase 3 decides it with the renderer) | — |
| 2.7-fix | dsp-repository | done | b6f3a359 | the move wrote 46 store modules' `//!` docs twice; deduplicated (docs only) | — |
| 2.8b | dsp-repository | done | be1a460e | R4: `datei_core::viewer::dt_paint` (painting, `ReadCursor` record/answer/replay), `datei_store::viewer::table_reads` + the renderer reads it needs (render, milestone_stamp, entity_links, relation_facts, render_chunk::unit_range); PreparedRow/PreparedTable/marks/NodeTarget to core. The live renderer's use (reference context) comes with datei-web, Phase 3 | — |
| 2.8 | dsp-repository | done | cb7c491a | datei-store-build: Rebuild, pipeline, load, lifecycle, materialise, convert_config, every write half; IrDb writes as extension traits (`ir::writes`); nav_prepare over the R4 split; 155 unit tests (Bazel: 4 crates' tests pass, clippy aspect clean) | — |
| 2.10 | dsp-repository | done | 1386589c | `datei_store_build_testing` (reproduction fixture over the ports fake); ADR-0008 twice-rebuild dump equal (volatile columns + `project_meta.created_at` row left out; canary: fails with the row); theme reads back equal (canary: fails without `set_theme_toml_in_conn`) | — |
| 2.4b | dsp-repository | done | 272a8e80 | `check-datei-no-fs.sh` (+16-case test) in `just check` and `docs/src/workflows.md`: no fs/process in ports, core, store-build; Connection::open only in IrDb, open_in_memory only in test code | — |
| 2.11 | dsp-repository | done | 356c6e94 (empty, result in body) | R9: Keller and Bibles, incubator `rebuild` at the pin vs datei-store-build from the same project dir + config: 67/68 tables equal each; only `project_meta.created_at` (schema creation time) differs. No preserve_order difference | — |
| 2.4c | dsp-repository | done | 80cbc69b | `check-datei-no-fs.sh` leaves test code out of both rules (temp models, source scans, raw inspection connections); gate test both ways | — |
| 2.9 | dsp-repository | done | b0b3fa1a | engine integration tests moved: core 26 files/195, store 6/27, store-build 123/1195 (Bazel); renderer tests (Phase 3), testcorpora and Parzival `tei_corpus` tests, `chrome_theme_doc`, `vocabulary_guard` not moved, listed in the body; counts 2728 pin / 2347 moved; `engine_source` reads split modules across crates (canary); `edited_css_seed` filter tests restored; compile_data, clippy, check-adr-refs pass | — |
| 2.2 | dsp-repository | done | b926dc08 (empty, table in body) | placement table as applied (IrError row: variants by name; a Tests section); the file stays beside the plan as spec state | — |
| 2.7b | dsp-repository | done | — (plan only) | the `datei_store` checkbox's "handle type for `datei-web`" clause moved to Phase 3 (Deferrals); the rest of the item was done in 5efb7fdd | — |
| 2.4c-fix | dsp-repository | done | 5bc11c78 (fixup!) | `docs/src/workflows.md`'s gate row said test code may only open a connection in memory | — |
| 2.12 | dsp-repository | done | 93d65244 | ADR-0009 loses the crates and gates Not-yet lines; ADR-0003's DaTEI line and both CONTEXT Not-yet sentences narrowed to web/server; crate list in body; full `just check` and `just test` pass | — |
| 2-review-1 | dsp-repository | done | 8435debb, 0684b6fa, 3b901d3b, deaf0954 (fixup!), 25a824dd | review fixes: gate exempts only crate tests/testing, tests.rs, *_tests.rs and an inline `#[cfg(test)] mod`, and counts the deadpool pool as an opener; SVG attributes with a backslash dropped (escaped `fill` beacon; canary); contract checks `projects()` sorted (canary); store-build visibility narrowed; stale incubator-layout docs | — |
| 2-review-2 | dsp-repository | done | d38fc6b4, 972042a1 (fixup!) | re-review: store-build visible to datei/web again (ADR-0009 lets its testonly targets seed tests); pool rule matches `deadpool_sqlite`, not any `Config::new`; failure message names test-code shapes. Cap reached | — |
| 2.5 | dsp-repository | done | 6ae0f18f | `eng.yaml`: security reviewer on `datei/store/**`, `core/src/chrome_theme.rs`, `core/src/output/svg_sanitise.rs`; validate ok; full `just check` and `just test` pass after it | — |
| 3.1 | dsp-repository | done | 51f5ca7d | shared_datastar: `Get::when`/`Get::after` (scoped submit), `submit_naming_focus()` (+`.when`) for option_switch and submit_with_focus (native submit, no morph, so the builder stays), `%0A`/`%0D`; grants datei/web, datei/server | — |
| 3.3 | dsp-repository | done | 19d20da3 | ADR-0007 seam rule 1 allows the `datastar_js` filegroup (a file, not a crate); filegroup in cpe/BUILD.bazel visible to datei/server; vendor README + ARCH-MAP record it. SHA pin test comes with datei-server | — |
| 3.2 | dsp-repository | done | ee55aca3 | golden crawl: pin presenter in process at `/datei`, fixture + `golden/datei.toml` (both views published, theme: tokens, Jost, logo, home URL, CSS), identity encoding, route set + links followed + `@get` fragments with Datastar-Request; 127 requests; deterministic; harness in commit body (scratch `p3/inc-pin`) | — |
| 3.4 | dsp-repository | done | bc8545de | datei-web (viewer only): `datei_store::ReadHandle` + sealed `Reads` (reads take `&impl Reads`); live Table printer and driven grid over the R4 split (record/replay; `NodeReads`; `driven_reads::node_bindings_for`; `PaintEnv::for_cell` with marks); references joined after answering; IrDb wrappers left out; Bazel tests + clippy pass. Presenter views not yet | — |
| 3.6 | dsp-repository | done | dcb8b79d | datei-server: presenter moved; `Project` + `load_project` (names port), models from `<dir>/<SC>.sqlite`; router without base + fallback; gate middleware (Extension<Arc<Project>>, X-Robots-Tag, Unknown 404 no-store); robots meta; `_static` table (nosniff + asset CSP); theme ?v= immutable/no-cache, weak ETag; no compression; shared_datastar actions; reproduction behind feature `reproduction` (testonly target); `datei_server_testing`; `Datei`/`DateiConfig`. Views still in server; integration tests not moved | — |
| 3.8a | dsp-repository | done | 2768a815, a097f162 | fix: `serve::Params<T>` answers 404 for unparsable path params instead of axum's 400 that echoed the path (incubator did too). Tests: golden crawl replay (127 requests equal but for listed changes), project gate (hidden header/meta, Unknown 404 no-store, names port), statics (completeness, SHA pin, traversal). Note: 2768a815's BUILD already declares the integration test whose sources land in a097f162 (analysis fails at 2768a815 alone; the session's squash covers it) | — |
| 3.7a | dsp-repository | done | c1837938 | public API narrowed to Datei/DateiConfig/Base (modules public only in the `reproduction` testonly variant); text tests: no pub item names another DaTEI crate; no IrDb opened/held outside `src/activation.rs`; GET-only router (canary) | — |
| 3.10a | dsp-repository | done | f42abc55 | ADR-0009/0003/0004 + access and datei CONTEXT Not-yet lines closed or narrowed; one ADR-0009 line left for the presenter views still in datei-server (its checkbox stays open) | — |
| 3.6-fmt | dsp-repository | done | 9e86bea3 | maudfmt panicked on an or-pattern `@match` arm in finder/page.rs (now a `@let` match), so `just fmt` had never formatted datei-server; formatted; full `just check` passes (on 9e86bea3), full `just test` passed (114 tests, before the format-only commit) | — |
| 3.11 | dsp-repository | done | (see git log) | eng.yaml: security reviewer on `areas/access/datei/server/**`; validate ok. Session re-validates eng.yaml | — |
| 3.8b | dsp-repository | done | 1449df79 | golden normaliser also reduces Datastar attributes with digit/dot modifiers | — |
| 3.9 | dsp-repository | done | (empty commit after 1449df79, result in body) | R9: Phase 2 models of Keller and Bibles served by pin tei-serve and datei-server at /datei; pin tei-compare (URL mode, listed changes normalised in a scratch edit) — Bibles and Keller 0 changed/added/removed. Scratch model clones deleted | — |
| 3.5b | dsp-repository | done | 828c77c9 | `datei_web::presenter`: page shell, edition header, landing/view list/reading pages, search page + popover + help + results, finder model + panel + request, index/entity pages, unit list, search_url/search_page/project_root/base/reading_state/header_links, search service types; loaders free fns in server (`finder::load`, `load_search`, `chip_hits`, `load_indexes`); theme split (`LoadedTheme` page part in web, `ServedTheme` in server); golden crawl unchanged (R9 not re-run); placement table deviation (pure modules it gave the server moved, as views name them) in body | — |
| 3.10b | dsp-repository | done | 9ef7dcd3 | ADR-0009 and datei/CONTEXT "pages rendered in datei-server" Not-yet lines removed (old text in body); check-adr-refs passes | — |
| 3.5c | dsp-repository | done | 8ed5df7f | every `html!` call argument in datei-web bound with `let` first (page_shell, help_frame, PageHeading::InHeader, Some, items.push), every `@match` on an expression via `@let`; reading page built from named parts; maudfmt no longer garbles it; golden crawl passes | — |
| 3.7c | dsp-repository | done | d3384120 | `//areas/access/datei/server:tei_compare` testonly rust_binary over `datei_server_reproduction` (`tools/tei_compare.rs`, docs say read model dirs and servers at a base); builds, clippy clean, `--help` runs; capability-deps gate passes | — |
| 3.8c | dsp-repository | done | 11aa9c45, c8a3f57f (format of d3384120) | server tests `theme.rs` (break serves valid part; font outside catalog not linked and logged, tracing-test; no theme: no link, 404) and `inert.rs` (hostile `a/one.xml` with on*, javascript: in @target/@ref, TEI and XHTML `<script>`; main view given a text slot; no `<script`, `on*=`, `javascript:` URL; positive check they arrive as data-*/tei-*); support `router_over`; Bazel tests + clippy pass | — |
| 3.7b-deps | dsp-repository | done | ae05b0fe | `scraper` 0.27 test-only crate spec (incubator's version) + repin, for `dom_compare`, `follow` and five test files | — |
| 3.7b-1 | dsp-repository | done | 3017a3bd | renderer tests into `datei-server/tests/renderer/` (314 tests, 45 files); `tests/support/{render,dom_compare,cross_links,follow}.rs`; `engine_source` spans `web` (its `srcs` filegroup); corpus/configurator tests dropped as Phase 2 did, listed in body; Bazel tests + clippy pass | — |
| 3.7b-2 | dsp-repository | done | 281fc049 | presenter tests into `datei-server/tests` (515 tests, 34 files); `tests/support/presenter.rs` (`<SC>.sqlite`, names map, `mount` nests at the base); reproduction-only hooks `ServeState::search`, `route_patterns`; rewritten/replaced/dropped in body (landing, `_static`, weak ETag, Datastar markup, names port, compression); Bazel tests + clippy + gates pass | — |
| 3.12 | dsp-repository | done | — (281fc049) | full `just check` and `just test` (114 targets) pass at 281fc049 | — |
| 3-review-1 | dsp-repository | done | 0379e45c, e43d379e, 272f4aa2 | review fixes: bare `{base}/_static` answered 500 naming `Arc<Project>` (axum Extension rejection) -> DaTEI's 404 (canary: 500 without the fix); an unreadable model dir entry no longer fails startup; core/store/store-build source scans get `web:srcs` (passed vacuously for the renderer); stray `.snap.new` removed, `*.snap.new` ignored; incubator `docs/architecture` pointers in 3 server modules and two doc lines fixed | — |
| 3-review-2 | dsp-repository | done | 738e804d | re-review: gate's `_static` handling in one `match`; `{base}/_static/` in the traversal test. Cap reached. Full `just check` passes; `just test` 114/114 Bazel targets pass, `test-scripts` had a transient exit-139 in `check-stand-in-fixture.test.sh` (22/22 on rerun, untouched by this phase) | — |
| 3b.1 | dsp-incubator | done | 5c506a45 | vendor.sh: copy keeps the incubator's Cargo.toml files and takes none from the pin; diff ignores every Cargo.toml (3 self-test cases, canary: fail without the drop); `--host <dir>` for da-tei; README "Cargo manifests". Checkbox 1 stays open until CPE is refreshed (3b.4) | — |
| 3b.2a | dsp-incubator | done | a66cfdc4 | DaTEI vendored into `da-tei/vendor` at 2a7dced3 (provisional: Phase 3 PR tip, not on main; re-pin to the merge commit): 8 CRATES (6 datei + shared/datastar, shared/names), DATA `areas/access/cpe/public/vendor`; 12 incubator-owned manifests from the BUILD files (testing/fake as packages, `reproduction` feature, `tei-compare` bin); `just da-tei vendor`/`vendor-diff` (in `ci`); not yet workspace members. Built once as members: all 12 compile | — |
| 3b.2b | dsp-incubator | done | d96a9068 | configurator + datei-test-support on the vendored crates; engine/presenter deleted; `datei-configurator-store` = module overlay + `MemoryFiles` (link_report and write paths turned out vendored); presenter tests through `datei_server::Datei` (`datei_test_support::presenter`); engine-source tests via `read_source`; testcorpora/Parzival/link_report tests in `tests/engine_corpus` (9 ignored pass with --release --ignored); vocabulary_guard + chrome_theme_doc moved; fmt/lint/boundary own crates (`own-crates.sh --host`); `test-vendored` runs vendored test binaries from `vendor/dsp-repository`; icu_locale_core +alloc; `just da-tei ci` passes (4544 tests) | — |
| 3b.3 | dsp-incubator | done | aa3aacbd | presenter showcase kept deployable: `crates/tei-serve` host over `datei_server::Datei` (symlinks `{SC}.sqlite` → bundle `data/{SC}/.tei-ir.sqlite`, labels → ProjectNames, own plain landing list); Dockerfiles' dep layer stubs all 16 members; all 3 images build, presenter image serves Bibles; `just repro` uses datei-server's tei-compare (Bibles: 0 changed); ci.yml re-tests prototypes running cpe/tools on change (side finding) | — |
| 3b.6 | dsp-incubator | done | 75c7e621 | CLAUDE.md: engine = vendored DaTEI crates, changes made in dsp-repository, manifests ours, own crates and what fmt/lint/boundary/test cover; 289 engine/presenter paths in CLAUDE/README/REVIEW/docs rewritten to `datei/<path>` (vendored module notation) | — |
| 3b.5 | dsp-incubator | done | 6c638910 | ADR-0013 amendment: manifests live in the incubator again (supersedes the 2026-10-02/10-08 copy rules), features Bazel unifies written into workspace entries, DaTEI vendored via `vendor.sh --host`, `own-crates.sh --host`; vendor/README.md likewise | — |
| 3b.4 | dsp-incubator | done | b22c18f8 | CPE pin e9d6261b → 2a7dced3 (provisional, as da-tei's); every PATCHED patch upstream → PATCHED removed, vendor-diff empty; CRATES + shared/{names,datastar,stand-in}; manifests per BUILD (shared-names, shared-datastar, shared-stand-in, sha2); .gitignore covers `sync/data/**/*.nq`; host compiles unchanged; tests follow Ready-token layout, host.rs drops the bare-instance check (DEV-7786 404); `just cpe test` links `test_files` for 3 crates; `just cpe ci` passes | — |
| 3b.4b | dsp-incubator | done | 8e99db32 | cpe/CLAUDE.md: the DEV-7627..7630 patch entries say upstream, PATCHED gone (resolves the 3b.4 deferral) | — |
| 3b.7 | dsp-incubator | done | 41ceb849 (empty) | Keller + Bibles read models at dfa37550 vs vendored: 68 tables each equal except project_meta.created_at (build time); repro Bibles 0 changed | — |
| 3b-review-1 | dsp-incubator | done | 1f3ed0ee | review fixes (rust, consistency, simplicity, dune, devops): datei-demo built the deleted crates (Critical) → stubs every member, -p tei-serve, image builds; `dockerfile-members` ci gate (canary); tei-serve logs unreadable entries / empty assets; da-tei/vendor/README.md read-only notice; ci.yml rule over known prototypes; cpe test_files gitignored; stale clippy.toml/generator/Dockerfile/.dockerignore/Cargo.toml wording; nested-backtick doc phrase | — |
| 3b-review-2 | dsp-incubator | done | ef58e793 | re-review fixes: broken doc link + grammar from the path rewrite, stale test comments; dockerfile-members discovers Dockerfiles and C-sorts (canary). Cap reached; remaining re-review Suggestions (gate in Python+sed, stub `lib.rs` comment, PATCHED note in two places) in Side findings | — |
| 4.1 | dsp-repository | done | dd471804 | `rebuild_with(.., &Control)`: `cancelled` asked before each step and each file of steps 1 and 4 (`RebuildError::Cancelled { step }`); hidden `fail_writes_at` sets `query_only` at a step (test seam); `rebuild` = default control; 4 tests, canary | — |
| 4.2 | dsp-repository | done | 5efb7fdd (Phase 2) | `IrDb::finish` (TRUNCATE checkpoint asserting (0,0), `journal_mode=DELETE`, close) and its test `a_finished_model_leaves_no_log_beside_it` landed with datei-store; nothing new | — |
| 4.8 | dsp-repository | done | 973ca509 | `Datei::new` (no I/O) + `activate` (once, outer catch_unwind); `activation.rs`: dir probe, start-up cleanup, discovery once, per project marker/source/config/ProjectFiles/build into `<SC>.building.sqlite`/finish/fsync/rename/dir fsync, guard, catch_unwind, load with name port; `RwLock<Discovery>`; gate 503 (Retry-After 30, no-store, robots when hidden); `Faults` + `ReadModel::panic_on_next_read` seams; 21 activation tests; canaries; `Datei::open` removed (incubator `tei-serve` used it) | — |
| 4.6 | dsp-repository | done | 808e5746 | ADR-0009's "no activation in the background, no marker and no 503 per project" Not-yet line removed (the checkbox was ticked before this round but the line was still there); datei/CONTEXT summary and access/CONTEXT Unknown-project Not-yet narrowed; Configuration entry names the current format's `[meta]` versions; check-adr-refs passes | — |
| 4.7 | dsp-repository | done | — (808e5746) | full `just check` and `just test` (114/114 Bazel targets) pass at 808e5746 | — |
| 4-review-1 | dsp-repository | done | 91d2df5a, 9caea1fb (fixup!) | reviewers rust, consistency, simplicity, dune, security, performance, observability, ivan (sonnet); verified by reading the code: load panic failed every pending project (now its own catch_unwind), marker written late, dir-fsync failure left a model behind, `chain` repeated `RebuildError::Step`'s cause, shortcode rule copied in cleanup, `project` log field leftovers, `lose_model_before_load` in prod builds, latch without timeout, stale "prebuilt" docs, ADR line silent on starting the activation, no Rebuild marker term; `just check` passes after | — |
| 4-review-2 | dsp-repository | done | 9217a44d, 3419e378 (fixup!) | re-review (consistency, simplicity, dune) of the fix diff: no Critical/Warning code defects; `activate_project` doc names the load panic, `chain` unit test, CONTEXT Rebuild marker wording (written before the build starts; deletion plus restart clears it; Project state uses the term). Cap reached; `just check` passes after; full `just test` last run at 808e5746 (114/114) | — |
| 5.1 | dsp-repository | done | b0396905 | `media_store::LiveDateiFiles`: projects() over known_projects + regular `datei.toml`; project() pins generation + manifest; FileSource by manifest with the shared `read_below` walk; manifest refusals; contract (pin incl.), manifest cases, projects() cases; canary | — |
| 5.2 | dsp-repository | done | 2196cd43 | vre-bridge `datei.rs` module comment: mapping DaTEI's contract, manifest `media`'s (comment only) | — |
| 5.3 | dsp-repository | done | 23165037 | `dpe_store::DpeProjectNames<R: ProjectRepository>` (name trimmed, empty = None); `Dpe::project_names()`; `contract::check_names` in datei_ports_fake; grants; canary. Plan item split: ARCH-MAP part left for 5.9 | — |
| 5.4 | dsp-repository | done | 6ef42b2c | `CompressionLayer` innermost in `assemble()` (default predicate + not `font/`); tower-http compression-br/gzip; repin; DPE+CPE test, canary. Checkbox stays open for the DaTEI page and font parts (5.6) | — |
| 5.5 | dsp-repository | done | d32f2fe2 | access-server: `datei_config`/`datei_base_refusal`; `mount` shared by CPE and DaTEI; `App` + `try_mount` (own catch_unwind per mount); `activate_datei_in_background` waits on CPE's JoinHandle; graceful shutdown sets the flag; 9 tests (log capture by a thread-local fmt subscriber: tracing-test's global init collides with init_test_otel); canaries | — |
| 5.6 | dsp-repository | done | c2c908ca | host tests over a real themed hidden build (083C, golden datei.toml exported to access/server): robots on page/`/`/theme.css/unmatched; theme.css immutable + weak ETag + 304; logo CSP equal to CPE's SVG; font immutable, nosniff, never compressed; DaTEI page compressed (closes the CompressionLayer item); canary | — |
| 5.7 | dsp-repository | done | 6ac37939 | `//areas/access/server:datei_bridge_fixture` (testonly lib) + `datei_bridge_fixture_writer` bin; `datei_store_build_testing::logical_paths()`; `shared_stand_in` granted to access/server; bridge-layout vs logical-path same pages test (canary); `just datei-fixture [media] [port]` (release build) run: 0ABC built in 379 ms, pages/theme/logo 200, unlisted 404 | — |
| 5.8 | dsp-repository | done | 3137a1f1 | docs: `docs/src/datei/operations.md` + SUMMARY; repo_structure crates; media CONTEXT `LiveDateiFiles` term; access + datei CONTEXT Not-yet; ADR-0009 three Not-yet lines + Enforced by; ADR-0003 line; access-server CLAUDE.md. Plan items split: ARCH-MAP media part (5.9), measured numbers in operations.md (5.10) | — |
| 5.11 | dsp-repository | done | — (3137a1f1) | full `just check` and `just test` (115/115 Bazel targets) pass at 3137a1f1; to re-run after ARCH-MAP, Measure and review fixes | — |
| 5.9 | dsp-repository | done | 66d07624 | ARCH-MAP via `/dune:dune-map update` (written without the skill's overwrite confirmation: the plan checkbox is the owner's ask): datei active (6 crates, kit 7, boundary rules, durable state, fp 4bf08d1ec27a), media `LiveDateiFiles`, dpe `dpe-store` + edge to datei-ports, server mount/compression/activation; overview; date 2026-12-04. Other components stale before this phase (names, stand-in, datastar, cpe, sync, vre-bridge, deposit/server, mosaic, dsp-cli) left as they were | — |
| 5.10 | dsp-repository | done | b074ef4b | Measure: Bibles at dfa37550 (`just da-tei demo-bibles`, `da-tei backup` → datei.toml, shortcode 086A) and Keller (H10 staged, backup TOML 083C) laid out in the bridge layout by a scratch script (flat `fNNNNN.bin`, manifest, `.ready`); release `access-server` (CPE off) under `/usr/bin/time -l`, WAL sampled every 0.1 s: Bibles 23.0 s / RSS 562 MB / WAL 258 MB / longest stretch 12.4 s (search index); Keller 6 min 19 s / 1.76 GB / 2.24 GB / 2 min 29 s (derived state); incubator Keller baseline 4 min 29 s / 1.66 GB. Numbers in operations.md (in the review-fix commit) | — |
| 5-review-1 | dsp-repository | done | b074ef4b | reviewers rust, consistency, simplicity, dune, security, performance, observability, devops, ivan (sonnet; `eng:review:reference-reviewer` from eng.yaml unavailable); verified by reading code/tool source: fixture to own testonly package (stand-in grant), projects() entry check + warn, project_id span field, MEDIA_DATA_DIR warn for DaTEI, recipe trap + release writer, stale *Serve DaTEI* pointers, CLAUDE.md/ADR-0008/root CONTEXT, operations log lines, ARCH-MAP stand-in/conventions/fingerprints. `just check` passed; `just test` 115/115 Bazel, one transient segfault (exit 139) in `check-stand-in-fixture.test.sh` that passed 22/22 on rerun | — |
| 5-review-2 | dsp-repository | done | ca37c5c9 | re-review (consistency, simplicity, dune) of b074ef4b: no Critical; Warning media CONTEXT `LiveDateiFiles` silent on the datei.toml warning → fixed; suggestions taken: one `configuration` path, datei Used-by names `server/testing`, root CONTEXT media blurb; media fingerprint renewed. Cap reached. Full `just check` and `just test` (115/115) pass on the tree of ca37c5c9 | — |
| final-review-fix-1 | dsp-repository | done | f0d13b32 | owner finding: a `configuration()` port error was `BuildError::Port` ("the port: the project's document is missing"); now `BuildError::ConfigurationUnreadable` ("datei.toml could not be read", `PortError` as source). Table test (Unavailable) and NotFound test assert the logged chain names datei.toml; canary: both fail without the fix. `bazel test //areas/access/datei/...` 12/12 and `just check` pass; sonnet rust + consistency review clean | — |
| final-review-fix-2a | dsp-repository | done | 10fed48e | media `RESERVED` += datei.toml, file-layout.xml (case-insensitive; test + canary); `projects()` runs `check_generation` and logs a token naming no real generation (test + canary); datei-server `Faults::fail_writes_at` gated behind `reproduction` (store-build's `Control::fail_writes_at` left public: a feature variant of `datei_store_build` would sit beside the plain one under one crate name) | — |
| final-review-fix-2b | dsp-repository | done | a47fb81b | CPE `cpe.js` ETag weak (`W/`), test updated (canary) | — |
| final-review-fix-2c | dsp-repository | done | b584363b | stale incubator doc comments (route, snapshot/bundle/prebuilt, configurator handlers, Phases C–F, dt_filter caller, schema error text); `backup_loaded_snapshot` → testing `copy_read_model`; `tei_compare` one spelling; server CLAUDE.md `{base}/`; ADR-0012 Not-yet scoped to KDL; vendor README three users | — |
| final-review-fix-2d | dsp-repository | done | 646d9d1a | datei CONTEXT without incubator history + display glossary (View, Display unit, Chunk, File-driven view, Window, Witness, Band); "DaTEI page" wording; media CONTEXT Stored name / File manifest; point-in-time wording in ADR-0004/0008/0009/0012, ARCH-MAP; operations.md: Updating a project, Sizing (example measurement), tei_compare, contract/fonts links; workflows.md datei-fixture | — |
| final-review-fix-2e | dsp-repository | done | 79a5c15b | review (consistency + rust, sonnet): Rebuild marker log wording, media Reserved name entry, test comment, cpe CONTEXT weak ETag; full `just test`, `just check`, ADR refs, commit-lint green | — |

## Deferrals

- Phase 4 -> dsp-incubator re-pin: `Datei::open` is gone; the incubator's `tei-serve` (Phase 3b) calls it. Moving the vendor pin past Phase 4 moves `tei-serve` to `Datei::new` + `activate` (or `serve::build_readonly_state`, feature `reproduction`).
- Phase 4 -> Phase 5: `access-server` runs `Datei::activate` in `spawn_blocking` on a multi-thread runtime; measure the longest stretch with no cancellation check.

- Phase 0: scope (Warning): `DirectoryFiles::file` follows symlinks under `files/` and reads without a size or file-type limit
  (security review). A symlink, FIFO or huge file delivered into a project directory would be read. Not fixed: the incubator
  configurator's adapter only; the bridge/media side in dsp-repository (Phase 5) should refuse non-regular files and cap sizes.
- Phase 2 -> Phase 3: the `eng.yaml` security-reviewer entry for `areas/access/datei/server/**`; validation refuses a glob
  with no tracked file until `datei-server` exists. Added to Phase 3's checklist.
- Phase 2 (review, deferred): dune: a gate refusing write SQL (`INSERT|UPDATE|DELETE|CREATE`) in `datei-store/src`
  outside `schema.rs` and the finishing write; a ban on filesystem crates (`walkdir`, `glob`, `tempfile`, `dirs`,
  `fs-err`) for ports/core/store-build in `check-capability-deps.sh`. devops: `check-capability-deps.sh` reads
  process substitutions `set -e` cannot see and asserts no "at least one BUILD file checked" (pre-existing).
  rust: `IrDbWrites` holds receiver-less functions (kept: the engine's `IrDb::f(conn, …)` call sites move unchanged).
- Phase 2 -> Phase 3: `datei_store`'s handle type for `datei-web`. Its shape follows the renderer's reads, which move
  with `datei-web` in Phase 3; the store's reads are plain functions over `&Connection` until then. Added to Phase 3's
  checklist before the viewer-files item.
- Phase 3 review (not fixed, for the session's final review): (a) ARCH-MAP.md's `areas/access/datei` component still
  reads `status: planned`, "today only CONTEXT.md", crates "Not yet in code", Fingerprint `none`, and lines ~187/190
  "DaTEI (not yet in code)": the map is `/dune:dune-map`'s to update (dune, consistency). (b) `scope`:
  `:datei_store_build` (non-testonly) is visible to `datei/web`, so only review keeps it out of `datei_web`'s deps; a
  testonly variant granted to web would make it structure (dune DUNE-002). (c) `datei-server` reaches `datei_store`
  and `datei_core` through `datei_web`'s `pub use datei_store::*` (`datei_web::ir::…`, `datei_web::ReadHandle`), and
  `SERVER_DEPS` names neither; direct deps and a narrower web re-export (dune DUNE-003). (d) ~30 doc pointers to the
  incubator's `docs/architecture/*.md` remain in core/store/web modules (consistency, round 2). (e) `expect`s on the
  request path in `web/src/presenter/search_page.rs` (moved code, documented invariants) and no `CatchPanicLayer`
  (rust). (f) Static routes `/{project}/{search,theme.css,logo.svg,index}` shadow a view of that slug; no slug
  reservation (rust).
- Phase 3b (3b.4): `cpe/CLAUDE.md` (the `draft-project-seams` and later entries, ~lines 3505-3650) still describes the DEV-7627..7630 patches as listed in `vendor/PATCHED` and pending upstream; after the pin move they are upstream and PATCHED is gone. `vendor/README.md` is updated; CLAUDE.md's entries are not (docs-only, for the next round or the final review).
- Phase 3b: checkbox 3 (DaTEI crates vendored at the Phase 3 merge commit) stays open: both da-tei/vendor and cpe/vendor are pinned to 2a7dced3 (Phase 3 PR tip, provisional by owner decision). When the dsp-repository stack merges: `just da-tei vendor <merge sha>` and `just cpe vendor <merge sha>`, compare BUILD.bazel/MODULE.bazel against the manifests, `just da-tei ci`, `just cpe ci`, then tick.

- Phase 4 review (cap reached, for the session's final review): (a) `scope`: test seams compiled into production
  types: `datei_store::ReadModel::panic_on_next_read` (an `AtomicBool` load per read) and
  `datei_store_build::rebuild::Control::fail_writes_at` are `#[doc(hidden)] pub`, not feature-gated; gating them needs
  testonly crate variants of store and store-build whose two copies would meet in datei-server's test graph
  (dune, rust, security, simplicity). (b) `scope`: cancellation is checked between projects, steps and files of
  steps 1 and 4 only; `apply_config`, derived state, the search/fields builders, `nav_prepare` and the final
  checkpoint/fsync are uninterruptible (performance; Phase 5 measures the longest stretch, Phase 6 sizes the stop
  grace). (c) `scope`: a slow or huge deposit holds every later project pending (builds are sequential, no size cap
  or per-project deadline; security). (d) planted symlinks at a sidecar name (`<SC>.sqlite-wal` etc.) survive the
  start-up cleanup, which the plan restricts to regular files (security; directory is server-owned). (e) no test
  for a panic while loading, a failed directory fsync, or a shutdown between build and load (consistency).
- Phase 5 (from Phase 0's deferral): `media_store::LiveDateiFiles` refuses symlinks and special files at and below the
  generation (regular files only), but caps no file size, as `LiveDepositedFiles` caps none; a huge deposited file is
  read whole into memory during a build. Open for the session's final review (`scope`: a cap is a new limit the plan
  does not set).

- Phase 5 (review, refuted or out of this phase): `read_below`'s check-then-read symlink race (security; CPE's
  reader since DEV-7985, exploitable only by a writer of the stand-in, the bridge's trust domain): open with
  `O_NOFOLLOW` and read from the handle, for `media`'s owner. Interrupted builds: a stop grace shorter than the
  longest stretch without a cancellation check (Keller 2 min 29 s in the derived state, Bibles 12.4 s in the
  search index) turns every redeploy during a build into an interrupted build the marker counts (performance) ->
  Phase 6 sizes the grace period (or a check per batch in those steps, a store-build change). The file manifest's
  name, format and version are written out in the bridge, in `media-store` and in the access-server fixture
  (dune): a shared home (`shared-stand-in`) or one golden both sides read would pin it; a design change for the
  owners of the contract (`vre-bridge/core/src/datei.rs` says changes are agreed between them).

## Deviations

- Phase 0: proposed: `StoredName` accepts `""`, `.`, empty and `.` segments (decided: refuses only `..` segments, leading `/`, `\`,
  NUL). Rust and security reviewers propose refusing an empty name and empty/`.` segments too: `""` or `.` resolves to the
  `files/` directory (EISDIR, surfaced as `Unavailable`/500 rather than a manifest error), and `a.xml` vs `./a.xml` escape
  the duplicate-stored-name check. Left as decided; for the owner.
- Phase 0: provisional: `ProjectFiles::open` also refuses a layout entry whose stored name is `file-layout.xml` or
  `file-manifest.json` (`ProjectFilesError::ReservedName`), so a file of the edition can never alias the layout or manifest.
  Alternatives: reserve the names in `LogicalPath::new` (touches upload), or document the quirk. Chosen as least scope. dd4f70de.
- Phase 0: provisional: the configurator opens projects with `da_tei::files::open_project` (returns `ProjectFiles`);
  `DirectoryFiles` is private. `OpenError` is `NoLayout`/`Unparseable` (with hints, 409) or `Files(ProjectFilesError)`;
  `files_error_status` maps `Unavailable` to 500, all else 409. Error messages quote names and paths with `{:?}`, so
  configurator messages now read `"odd/main.odd"` where they read backticks. fbb75244, dd4f70de.
- Phase 1: provisional: beyond the plan's file list, the review fixes also touched ADR-0004 (a Not-yet line for DaTEI's
  `text/html` popover and missing end-to-end suite), the root `CONTEXT.md` and `vitrinli/CONTEXT.md` (stand-in no longer
  "hand-fed", DaTEI no longer "a seed"), and `CONVENTIONS.md`'s copy of the scope list. Alternative: leave them stale
  until a later phase. Chosen because each contradicted the rewritten ADRs. 43069509, 46e524da, 37de5d57.
- Phase 1: provisional: ADR-0009 and `datei/CONTEXT.md` name Keller (083C) as the first project and 086A second (they
  said 086A first), following the plan's Overview; the fragment and end-to-end deviations say "No end is scheduled",
  since the plan gives them no end condition. 88147799, 54ce5c9d.
- Phase 1b: resolved by the session: the plan's checkbox "ADR-0003 names `dpe-store` among DPE's crates" assumed ADR-0003
  lists crates per capability; it lists capabilities. The plan item now says `dpe-store` is named, as not yet in code,
  in `areas/access/CONTEXT.md`'s DPE crate list and in ADR-0009, which the commit does. No owner decision changed.
- Phase 2: committed: R13 says the RUSTSEC-2026-0194/0195 ignores in `justfile` and `osv-scanner.toml` are removed. They
  stay, reworded: quick-xml 0.37.5 remains in Cargo.Bazel.lock through oxigraph (`oxrdfxml`, `sparesults`, vre-bridge-lift's
  dependency, added after the plan was written), and `cargo audit` fails on it without them (checked). vre-bridge-lift loads
  N-Quads only. Alternative: none short of dropping oxigraph. e57d1140.
- Phase 2: decided (Dominique, final review, accepted, with a wording fix: a missing `datei.toml` is logged naming it, as the layout is): `PortError::NotFound`'s path is `Option<LogicalPath>` (plan: `NotFound { path }`), as
  `Unavailable`'s is: `None` is a missing layout or configuration, which have no logical path (R16). Alternative: a fourth
  variant naming the document. 51db59c0.
- Phase 2: decided (Dominique, final review, accepted): `ProjectFilesError`'s `Display` no longer prints its source (plan's one convention for both error
  types); callers that log with `%error` lose the cause unless they walk `source()`. c822818f.
- Phase 2: decided (Dominique, final review, accepted): the core/store error split maps each `CoreError` variant onto the store `IrError` variant of the same
  name (to come with datei-store) instead of an `IrError::Core(CoreError)` wrapper, so existing matches keep working.
- Phase 2: committed: the plan says the gate allows `open_in_memory` in test code; `check-datei-no-fs.sh` now leaves
  test code out of both rules (filesystem and `Connection::open`), since the moved integration tests keep models in
  temporary directories, read the engine's sources and open raw connections to inspect or corrupt a model.
  Production code is held as before. Alternative: rewrite ~50 tests to inspect through `IrDb`. 80cbc69b.

- Phase 5: decided (Dominique, final review, accepted): the plan refuses "two entries with the same stored name"; `LiveDateiFiles` refuses a stored
  name shared by keys of *different* IRIs only (ASCII case-insensitive), because the bridge's `plan_files` gives two keys
  of one IRI one download and so one stored name; refusing those would fail valid bridge output. b0396905.
- Phase 5: decided (Dominique, final review, accepted): the plan's font URL `/datei/_static/fonts/jost-regular.woff2` does not exist: bundled face files
  carry a digest (`jost-regular.<sha8>.woff2`, `bundled_fonts::face_file_name`); the host test finds the face through the
  family stylesheet the page links. c2c908ca.
- Phase 5: decided (Dominique, final review, accepted): the `media/store/BUILD.bazel` item's "fixtures copied with `copy_to_directory`" has no object: the
  adapter's tests write every fixture into a temporary directory (no committed fixture, no runfiles symlink). b0396905.

## Side findings

- Phase 3 review suggestions: no `nosniff` on `/{project}/{view}/css` and `theme.css`, no CSP/frame-ancestors on pages
  (security; host-level later); filter-option links' `click__prevent` swallows ctrl/cmd-click (maud-datastar); three
  raw-JS non-action Datastar expressions sit outside the builder rule (maud-datastar); `#q`/`input[name=focus]` are JS
  strings with no markup-side test (ivan); `ProjectRoot::hidden` duplicates `Project::hidden`, `LoadedTheme::has_logo`
  getter on a pub field, `lib.rs` `api_tests` string-matching (the plan's text test, kept) (simplicity); logo link and
  title link share an accessible name (a11y); `theme::load`'s `expect` at load time (rust). Missing lens:
  `eng:review:reference-reviewer` (eng.yaml resolves it; no such agent type available).

- Phase 0: `PortError::Unavailable` and `ProjectFilesError::Read` both print their cause and declare it `#[source]`, so a
  chain-walking reporter repeats it; `LayoutUnreadable`/`ManifestUnreadable` print but do not chain. Pick one policy when
  the port moves to `datei-ports` (the plan wants `source()`).
- Phase 0: `LayoutError::BadPath` (pre-existing) quotes paths with backticks, not `{:?}`; a crafted `file-layout.xml` target
  can put a line break into a log line. Worth fixing when the layout moves.
- Phase 0: `write_file_layout` and `load_artefact` resolve `files/{logical path}` directly: a configurator project directory
  is "stored name = logical path, no manifest". A `files/file-manifest.json` dropped into one would disagree with them.
- Phase 0: after fix round 2 (cap reached) no third review ran; open Suggestions: name the fixed-name set once (`FIXED_NAMES`)
  for `ProjectFiles::open` and `DirectoryFiles`; "port" wording in a few comments (`pipeline.rs`, `parser.rs`, `create.rs`, reload).
- Phase 0: dune review suggests renaming `PortError`/`file-port.md`/`*_port.rs` tests to `FileSource` vocabulary; not done
  (the plan names `PortError`).
- Phase 0 (review loop 2026-11-19, 1987f16d): `DirectoryFiles` now reads `file-manifest.json` from the project root, beside
  `file-layout.xml`, not from `files/`: an uploaded `files/file-manifest.json` (a `.json` upload is `Ignored` but still written)
  made every `open_project` fail with 409. `file-port.md` now says a configurator project has no manifest.
- Phase 0: open (Warning, owner): an upload whose TEI file sits at logical path `file-layout.xml` is registered, written into
  the layout, and then every `ProjectFiles::open` fails with `ReservedName` (409) until the file is deleted. Worked before this
  branch. Fix belongs with the open `ReservedName` deviation (reserve the names at upload / in `LogicalPath::new`).
- Phase 0: open Suggestions from the final review: the "no file-manifest.json" info log fires on every configurator open
  (debug?); `ReservedName` message gives no reason or remedy; layout location hard-coded in `read_layout_or_empty`,
  `write_atomically` and `print_dropped_artefacts`; `StoredName` does not refuse `:` (Windows only); `iiif` values unchecked
  (check scheme when dereferenced); stale "SHA-256" wording in the generated layout header, `file-layout.md:4`,
  `assets.md:41`; "file port" in `glossary.md` (Rebuild row).
- Phase 1: ARCH-MAP.md's `areas/access/datei` and `areas/access/media` entries still say DaTEI's port "waits" and
  `datei-server` is "expected"; they contradict ADR-0009 until Phase 5 refreshes them (`/dune:dune-map`). Phase 2 agents
  load the datei kit from ARCH-MAP; read ADR-0009 first.
- Phase 1: the Ready token's fixed file name and whether `datei.toml` carries a format identifier and version are written
  nowhere in this repository (H1 settled them with the bridge session). Phase 4 ("refuse a file that is not the current
  format") and Phase 5 (`projects()` checks the token by name) need both; record them in `datei/CONTEXT.md` then.
- Phase 1: reviewers (simplicity, dune) find ADR-0009 heavy with mechanics (file names, marker, mount paths, header names)
  that docs/adr/CLAUDE.md would put in CONTEXT or docs/src. Kept: the plan's Phase 1 checklist asks ADR-0009 to state them.
  Worth trimming once `docs/src/datei/operations.md` exists (Phase 5).
- Phase 1: a failed project (crash-loop marker included) answers 503 with `Retry-After`, though it needs an operator
  (architecture review). As planned; consider a different signal when Phase 4 lands.
- Phase 1: nothing fences new SQL out of `datei-server` beyond the three named sites until DEV-7939 (dune review).
- Phase 1: the plan's Phase 2 placement rule says "`datei-store` reads", but the step that finishes a built model
  (checkpoint, journal mode, close) is an `IrDb` method in `datei-store` (Technical Considerations, Phase 4), now stated in
  ADR-0009 and `datei/CONTEXT.md`. Phase 2's placement table should allow that one write.
- Phase 1: review cap reached after fix round 2; no third review ran. Open Suggestions left: shorter ADR-0009 mechanics
  (see above), a `Rebuild marker` term in `datei/CONTEXT.md`, the `datei-store-build` → `datei-store` BUILD grant noted
  as a Not-yet line once Phase 2 decides it.
- Phase 1b: ARCH-MAP.md still describes DaTEI's port as `projects()` + `file(shortcode, name)` (lines ~1543-1561, 664,
  1685), has no `dpe-store`, and its fingerprints for `areas/access/{datei,media}` are stale (dune, consistency
  reviews). Refresh with `/dune:dune-map` before Phase 2 agents load the datei kit from it.
- Phase 1b: dune review proposes moving the **Stored name** and **File manifest** definitions from `datei/CONTEXT.md` to
  `media/CONTEXT.md` (their owner). Kept in `datei/CONTEXT.md` as `media`'s, as the Phase 1b checklist asks; worth
  moving when Phase 5 builds `media`'s adapter.
- Phase 1b: open Suggestions: name `datei-ports`' error variants in ADR-0009 so `UnknownProject` from `project()` (a
  failed project, 503) is not read as the Unknown project 404; say whether the configurator's `FileSource` lacks
  `configuration()` or answers `NotFound`; a `dpe/CONTEXT.md` note on `dpe-store`; fewer restatements of "DaTEI reads
  neither the manifest nor stored names" across the ADRs and CONTEXT files (simplicity review); a `media-store` test
  with a Logical path `datei.toml` mapped to another Stored name (Phase 5).
- Phase 1b: review cap reached after fix round 2; the two fixup! commits are for the finalizer to fold into 5045930b.
- Phase 1b: `just check` needs `maudfmt`, which is on PATH only inside `nix develop`.
- Phase 2: the hub's `serde_json` has `preserve_order` (and `float_roundtrip`); the incubator's does not. Every
  `serde_json::Value`/`Map` DaTEI serialises now keeps insertion order instead of sorting keys: `chrome_contract::json_schema`
  was fixed (sorted explicitly); `config_doc`, `search_dimensions`, `dt_file_selection`, `css_writer`, `view_config`,
  `fields`, `convert_config`, `search_result_sets` also build or re-serialise `Value`s. The R9 comparison will show any
  stored difference.
- Phase 2: lightningcss resolves to 1.0.0-alpha.72 and parcel_selectors 0.28.3 here (incubator: alpha.71 / 0.28.2).
- Phase 2: working state for the split lives in `01-feat-datei-integration-phase2-placement.md` beside the plan (spec state).
- Phase 2 (resume notes for 2.7/2.8, round 1): the executor's scratch
  `/private/tmp/claude-501/-Users-dominiquesteinbach-repos-dasch-swiss-dsp-incubator/226d1b1d-854f-477f-86d1-5d72e156183d/scratchpad/p2/`
  holds `pin/` (the engine at dfa37550), `ws/` (a Cargo workspace whose manifests point `[lib] path` at the worktree's
  crates, for fast `cargo check` / `cargo fix` of unused imports; Bazel stays the gate), and `tools/` (`deps.py` module
  graph, `items.py` top-level item splitter, `extract.py` pure-item extraction, `split.py` read/write classifier). Name-based
  call propagation in `split.py` over-captures (common method names); the working method is: classify items by direct write
  SQL only, then let `cargo check` of datei-store move every item that fails to resolve into datei-store-build. `impl IrDb`
  blocks must be split per method; write methods become an extension trait in datei-store-build (no inherent impl across
  crates). `SkipReason::from_str` is now `from_label` (callers in driving_file.rs:617, toc.rs:613). Store reads need
  `Gap::as_i64`/`Gap::from_i64` where they bound or read `Gap` through rusqlite. The fs/Command/`Connection::open` gate
  script (2.4b) and `eng.yaml` (2.5) wait for the store and store-build crates; eng.yaml must be the round's last chunk
  (the session re-validates it), and `areas/access/datei/server/**` matches no file until Phase 3, so `eng_yaml.py validate`
  refuses that entry now: add it in Phase 3.

- Phase 2 (resume notes, round 2): scratch `p2/ws` now also holds `core-testing`, `store` (lib path
  `areas/access/datei/store/src`), `build` (store-build, with `[[test]] integration` at `tests/main.rs`),
  `build-testing`, and `r9` (the R9 harness: `r9 <configurator project dir> <datei.toml> <out.sqlite>` rebuilds
  a `file-layout.xml` + `files/` directory through the ports fake with datei-store-build and finishes the
  model). `p2/inc-pin` is a detached worktree of dsp-incubator at dfa37550 with `target/release/da-tei` built;
  remove it (`git -C dsp-incubator worktree remove --force`) when the phase closes. `p2/r9/` holds the
  references: `kref/keller` (Keller project dir + `.tei-ir.sqlite`, `hash-kref.txt`), and, from
  `p2/r9-bibles-ref.sh`, `bref/bibles` + `bbackup/bibles.toml` (the exported configuration the
  incubator's `rebuild` used); `p2/r9-run.sh` runs the harness on both and writes `hash-kmine.txt` /
  `hash-bmine.txt` (`scratchpad/tablehash.sh` format: table, rows, hash, build-time columns left out).
  Tools for the remaining moves: `tools/{mkpub,adduse,inswrites,testuses,clippyfix,move,fiximports}.py`
  read cargo's output and fix visibility, trait imports, test-module imports and clippy allows.
  Not built yet: the "handle type for datei-web" (the `datei_store` checkbox stays open for it; Phase 3
  designs it with the renderer); the renderer's own use of the R4 split (reference context) is Phase 3's.
  Engine doctests do not run under Bazel; `cargo test --doc` on core fails on 5 `predicate_css` doctests
  that name `datei_engine` (pre-existing, round 1).
- Phase 2: not moved with the tests: `vocabulary_guard` (incubator docs and crates) and `chrome_theme_doc` (incubator
  doc). Its code checks (no "synopsis", "ingest", old prefixes) could become a repository gate over
  `areas/access/datei`. The five tests reading datei-test-support's Parzival `tei_corpus` (4.8 MB of edition data) are
  left with the testcorpora tests for Phase 3b.
- Phase 2 (2.9): the scratch `p2/tmove/` holds the staging (`orig/`, `phase3/`, `corpus/`, `notmoved/`, the dropped
  lists) and `p2/tools/{tsetup,dropcorp,tcount}.py`; Phase 3 moves `phase3/` files whole and the dropped tests listed
  in b0b3fa1a's body.
- Phase 2 (review Suggestions): `FakeProject` has a consuming and an in-place API; `join_*_causes` in
  `store/src/ir/error.rs` are three copies; `ReadModel` errors carry absolute paths and panic text (the server must log,
  not render them); `JournalMode::Rollback` on a live WAL file is trusted, not checked; `IrDb::conn()` is public (as
  planned); theme CSS must stay a separate `theme.css`, never inlined in `<style>`; `ReadCursor::Replay` does not
  check that every answer was used; `register_source_file` takes `&LogicalPath`, `deregister_source_file` `&str`;
  ADR-0009's Enforced-by names the filesystem gate but not its connection rule; ARCH-MAP.md's datei entry wants
  `/dune:dune-map` (edges changed: store-build visibility, ReadModel's pool).

- Phase 3 (resume notes, round 1): scratch `p3/` holds `inc-pin` (detached incubator worktree at dfa37550; its
  `datei-presenter/tests/golden_crawl.rs` is the golden harness, and `src/serve/reproduction.rs` carries a SCRATCH
  `normalised()` in `change()` for the R9 run; remove the worktree at phase end), `inc-target` (its cargo target),
  `ws` (Cargo workspace over the repo crates incl. `web`, `server` (feature `reproduction`, `[[test]] integration`,
  `src`/`tests` symlinked), `server-testing`, `shared-datastar`, and the scratch runner `serve-models`; build with
  `CARGO_TARGET_DIR=p2/ws/target`), `tools/{genericize,wraphandle}.py` (turn store reads into `&impl Reads` /
  wrap a `&Connection` argument into `ReadHandle::new` from cargo's JSON), `r9/` (models cloned from `p2/r9/
  {kmine,bmine}.sqlite` as `inc/<SC>/.tei-ir.sqlite` and `repo/<SC>.sqlite`; `r9-run.sh` serves both at `/datei`
  on 8131/8132 and runs the pin's `tei-compare --data inc --baseline-url …/datei --candidate-url …/datei`).
  Still open in Phase 3: (1) move the presenter's views into `datei-web` (search_page, search_url, project_root,
  reading_state, header_links, finder/page, finder/request, search/help, search/results, the page shell and
  reading-page Markup of serve.rs, index/unit_list/search views), leaving handlers and SQL in datei-server; then
  drop ADR-0009's and datei/CONTEXT's "pages rendered in datei-server" Not-yet lines; (2) bind `@match`
  scrutinees with `@let` and move `html!` call arguments (`Some(html!{…})`, `PageHeading::InHeader(html!{…})`,
  `items.push(html!{…})`) into `let`s; (3) move the presenter's integration tests (incubator
  `datei-presenter/tests/*.rs`, ~20k lines, `tei_serve_boot`, `presenter_base`, `presenter_urls_from_project_root`,
  `page_width`/`presenter_finder` data-ignore checks among them) and the renderer tests staged in `p2/tmove/phase3/`
  into `datei-server/tests` (one binary; build models with `datei_server_testing`, the internals through the
  `reproduction` variant), counts in the commit body; `project_labels_file.rs` and `tei_serve_type_safety.rs` are
  replaced, not moved; (4) the `tei-compare` tool as a `testonly` `rust_binary` over `datei_server_reproduction`;
  (5) tests still missing: theme break / font outside catalog / no theme (incubator `theme_serving.rs` covers much),
  deposited `<script>`, `on*`, `javascript:` in `@target`/`@ref` render inert; (6) full `just check` + `just test`;
  (7) the phase review.

- Phase 3 (resume notes, round 2): committed 828c77c9 (views into `datei_web::presenter`), 9ef7dcd3 (ADR/CONTEXT
  Not-yet), 8ed5df7f (@let / let-bound `html!`), d3384120 + c8a3f57f (`tei_compare` testonly binary), 11aa9c45
  (theme and inert tests). Full `just check` and `just test` (114 targets) passed at c8a3f57f; their checkboxes
  stay open until the test move lands. Still open, in order: (1) chunk 3.7b, the test move, into
  `datei-server/tests` (one binary; the web crate's tests cannot name `rusqlite`, which the renderer tests do, so
  they go to the server too): the renderer tests staged in `p2/tmove/phase3/` (50 files, ~18k lines, `CRATE`
  placeholder -> `datei_web`, writes need `use datei_store_build::ir::writes::*`) and the incubator presenter
  tests (`p3/inc-pin/da-tei/crates/datei-presenter/tests`, 38 files, ~19.7k lines; `project_labels_file.rs` and
  `tei_serve_type_safety.rs` are replaced, `golden_crawl.rs` is already moved). They lean on the incubator's
  `datei-test-support` (`dom_compare` 660 lines, `cross_links`, `follow`, `rebuild_fixture`, publish helpers):
  port what they use into `server/tests/support` or `datei_server_testing`. Presenter tests build
  `<name>/.tei-ir.sqlite` under non-Shortcode names: rewrite to `<SC>.sqlite` with valid Shortcodes and
  `build_readonly_state(dir, base, hidden, names)` (`tests/support.rs` `router_over`); presenter internals are now
  `datei_web::presenter::*` (search_url, search_page, project_root, finder, ...) and `datei_server::serve::*`
  (reproduction feature). The fixture's views paint an empty grid: a test reading unit text needs a text slot
  (`tests/inert.rs` `paint_text`). Counts (moved / rewritten / dropped) go in the commit body. (2) full `just
  check` and `just test`, tick both. (3) phase review (cap 2). (4) remove `p3/inc-pin` and scratch databases.

- Phase 3b (resume notes, round 1): 3b.2 split: 3b.2a landed (vendored tree, not members); 3b.2b is the
  configurator switch, saved uncommitted as `git apply`-able patch
  `/private/tmp/claude-501/-Users-dominiquesteinbach-repos-dasch-swiss-dsp-incubator/226d1b1d-854f-477f-86d1-5d72e156183d/scratchpad/p3b/3b2-wip.patch`
  (apply at the incubator root on a66cfdc4). It: adds the 12 vendored manifests as workspace members and sets
  `[workspace.dependencies]` to MODULE.bazel's versions/features (serde_json preserve_order+float_roundtrip,
  lightningcss without default features, jsonschema 0.56, rusqlite +chrono, url +serde, clap +env, ureq
  defaults, insta filters/yaml, axum macros/ws); deletes crates/datei-engine and datei-presenter; adds
  `crates/datei-configurator-store` (lib `datei_configurator_store`: `pub use datei_store_build::*`, a `viewer`
  module joining store-build's and web's (2 ambiguous-glob warnings, `slot_render`/`render_chunk`, to resolve),
  a `files` module with `LogicalPathError` and `MemoryFiles` moved from the engine (configurator production code,
  `configuration()` answers NotFound)); renames `datei_engine` to `datei_configurator_store` in da-tei and
  datei-test-support; adapts `DirectoryFiles` to the vendored port (configuration() NotFound, `Option<LogicalPath>`
  paths, `PortError::unavailable`, `ProjectFiles::open(Box::new(..))`); imports `ir::writes::*` where IrDb write
  methods are used. `cargo check -p da-tei --lib` passes with it. Left (from `cargo check -p da-tei -p
  datei-test-support --all-targets`): `shortcode::Shortcode` (9 uses; now `datei_ports::Shortcode`: add a
  `shortcode` module to the overlay or rewrite the paths); `ir::readonly::ReadOnlyDb` -> `ReadModel` (7, main.rs);
  `IrDb::carried_query`/`view_toggles`/`column_control_html`/`render_preview_fragment` (handlers.rs) are free
  functions/`CarriedQuery::for_view` over `&ReadHandle` in `datei_web::viewer` now; `BuiltIndex`/`Entries` by
  reference (main.rs 690/697/2268); `&Connection` -> `&ReadHandle::new(..)` (main.rs 1635);
  `PortError::NotUtf8` gone (handlers.rs 10176); a `CoreError` -> `IrError` (handlers.rs 11378); three tests use
  `datei_presenter::serve::{build_readonly_state, serve_router}` (cli_rebuild.rs, rebuild_matches_chain.rs,
  web/unit_link_tests.rs): serve through `datei_server::Datei` over `<dir>/<SC>.sqlite` instead, or drop with a
  reason. Then: testcorpora tests (engine's corpus tests and the 5 Parzival `tei_corpus` tests, listed in Phase 2's
  b0b3fa1a body) into da-tei's tests; `fmt`/`lint`/`boundary` over own crates only (cpe/tools/own-crates.sh
  pattern, clippy `--no-deps`); `theme-check` against the vendored chrome contract. The engine at dfa37550 is
  extracted read-only at `.../scratchpad/p3b/pin/da-tei/crates/` for reference.
- Phase 3b review Suggestions, not fixed: test-vendored runs no doctests and stops at the first failing binary, and its --all-features build differs from `test`'s; `own=` preamble repeated in 4 recipes; `repro`'s models() duplicates tei-serve's link_models; tei-serve's read_labels and base nesting untested (`/edition/` answers 404, `/edition` the landing); a `datei/<path>` → crate directory map or recipe would help agents (dune); datei-configurator-store's "nothing that loads or renders" is doc-only (dune: a gate or a rename); presenter workflow's PR path filter does not cover crates/vendor (pre-existing; now guarded by dockerfile-members only for manifests); .dockerignore could drop vendored tests/BUILD files; vocabulary_guard dead `end` binding.

- Phase 4: `Datei::open` is gone (activation replaces it); the incubator's `tei-serve` host (3b.3) calls it and must
  move to `Datei::new` + `activate` over a port, or to `serve::build_readonly_state` (feature `reproduction`), at the
  next vendor pin. The incubator's configurator keeps `rebuild` (unchanged signature).
- Phase 4: `ProjectState::Failed` carries no reason (plan Technical Considerations: `Failed(reason)`): the reason is
  logged and nothing reads it, which strict clippy refuses as dead code.
- Phase 4: the Rebuild marker works only where `DATEI_READ_MODEL_DIR` survives a restart (stage's mount does;
  previews' `/tmp` does not); the 503 page does not tell a failed project from a pending one (ivan, Phase 1 note).
- Phase 4 review Suggestions, not fixed: observability: a per-project span and a closing "activation finished" line
  with counts, stable step ids, metrics for project state and build duration, error chains (toml excerpts, panic text)
  logged unsanitised; simplicity: `activate`/`activate_with`/`activate_with_faults` layers, `_static` decided in gate
  and `admit`, `panic_message` copied from datei-store, `Discovery` as `Option`, sidecar suffix list twice; ivan:
  build order is Shortcode order; dune: a test that only `activation.rs` names `IrDb::open` exists already
  (`text_rules.rs`), a DaTEI/CPE 503 parity test; rust: `Handle::block_on` needs a multi-thread runtime (documented by
  the host's `spawn_blocking` only), a typed load error, BuildError labels for marker vs building file. Missing lens:
  `eng:review:reference-reviewer` (eng.yaml resolves it; no such agent type).
- Phase 4: the brief asked to commit the uncommitted plan and journal with the first chunk; the executor never stages
  them (its rules), so they remain uncommitted for the session's spec-state commit.
- Phase 4: the "Remove the ADR-0009 Not yet in code lines" checkbox was ticked before this round while ADR-0009's
  line "no activation in the background, no marker and no 503 per project" was still there; removed in 808e5746.

- Phase 5: `just datei-fixture` builds `access-server` with `--config=release`; alternating it with a fastbuild
  `bazel test` discards Bazel's analysis cache each time (minutes per switch). The Measure item needs the release
  build; for a quick look, `bazel run //areas/access/server:access_server` with the same environment works too.
- Phase 5: `tracing-test`'s `#[traced_test]` cannot run in `access_server_test`: its one-time global subscriber
  collides with `init_test_otel`'s, and the poisoned `Once` fails every later traced test. The DaTEI log-line tests
  use a thread-local fmt subscriber (`logs_of`).
- Phase 5: `dpe-core`'s corpus holds several projects under one shortcode (`0801_*.json`); `project_by_shortcode`
  answers one of them, so `DpeProjectNames` names a shared shortcode after whichever the index kept.

- Phase 5 review suggestions not taken: `mount` takes two routers and DaTEI passes `datei.router()` twice;
  `Manifest::parse` deserializes twice (`Head` first, so a wrong format/version wins over a malformed `files`);
  the fixture's hand-rolled `json_string` could be `serde_json`; the `access-server` tests that park a blocking
  thread on `recv_timeout(30 s)` hang that long when an earlier assertion fails; `datei_hidden`'s
  `filter_map(parse().ok())` relies on `parse_hidden_projects` and `Shortcode` sharing `is_shortcode`; tower-http
  passes a strong `ETag` through on a compressed answer (DaTEI's theme ETag is weak); `X-Frame-Options` /
  `frame-ancestors` is in no baseline header; the `media_store_for_tests` grant to `datei-server` (a plan item) has
  no consumer yet; `media/CONTEXT.md`'s `LiveDateiFiles` and `access-server/CLAUDE.md`'s DaTEI section restate
  code at length. Refuted by measurement: brotli runs at tower-http's quality 4 by default, and the layer adds
  `Vary: Accept-Encoding` (tower-http 0.6.11 source); a `DATEI_BASE` above CPE's base is routed by static-prefix
  priority (shortcodes are four hex digits, so no project collides with `cpe`).
- Phase 5: measured with the release `access-server` over the bridge layout (scratch): Bibles 086A 23.0 s, RSS
  562 MB, peak WAL 258 MB, model 486 MB, steps load 7.0 s / config 0.005 s / derived 1.45 s / artefacts 2.0 s /
  search 12.4 s / navigation+finish 0.5 s; Keller 083C 378.9 s, RSS 1.76 GB, peak WAL 2.24 GB, model 2.64 GB,
  steps load 141.3 s / config 0.65 s / derived 148.6 s / artefacts 7.5 s / search 56.5 s / navigation+finish
  24.3 s. Incubator baseline (dfa37550, `da-tei rebuild`): Keller 269.1 s, RSS 1.66 GB. The Keller build in
  `access-server` is about 40 % slower than the incubator's; not investigated.

## Owner decisions

- none

## Final review decisions

Dominique, one at a time:
- RUSTSEC-2026-0194/0195 ignores stay while oxigraph pulls quick-xml 0.37: accepted.
- The no-fs gate leaves test code out: accepted.
- `PortError::NotFound { path: Option<LogicalPath> }`: accepted. Wording fix: a missing or unreadable `datei.toml` is logged naming it, as `file-layout.xml` is.
- `ProjectFilesError`'s `Display` leaves its source to `source()`: accepted.
- The store error repeats the core variants by name: accepted.
- `ProjectState::Failed` without a stored reason: accepted.
- Two keys of one IRI share a stored name; across IRIs it is refused: accepted. The bridge stays as it is.
- Digested bundled font names: accepted.
- media-store's tests generate their fixtures, none committed: accepted.
- The incubator showcase's plain landing list at `/`: kept for now; DaTEI stays without an overview. A styled host page is follow-up DEV-8204.
