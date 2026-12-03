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
| dsp-repository (2) | 34467d2e | feat/datei-integration-2, stacked on 1b | rebase | in-progress | — |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|-------------------|
| 0 | reviewed | dsp-incubator@788e8147 | 2 |
| 1 | reviewed | dsp-repository@22ecfbec | 2 |
| 0b | reviewed | dsp-incubator@5068f05a | 1 |
| 1b | reviewed | dsp-repository@f2345240 | 2 |
| 2 | reviewed | dsp-repository@34467d2e (copied from dsp-incubator@dfa37550) | 2 |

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

## Deferrals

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
- Phase 2: provisional: `PortError::NotFound`'s path is `Option<LogicalPath>` (plan: `NotFound { path }`), as
  `Unavailable`'s is: `None` is a missing layout or configuration, which have no logical path (R16). Alternative: a fourth
  variant naming the document. 51db59c0.
- Phase 2: provisional: `ProjectFilesError`'s `Display` no longer prints its source (plan's one convention for both error
  types); callers that log with `%error` lose the cause unless they walk `source()`. c822818f.
- Phase 2: provisional: the core/store error split maps each `CoreError` variant onto the store `IrError` variant of the same
  name (to come with datei-store) instead of an `IrError::Core(CoreError)` wrapper, so existing matches keep working.
- Phase 2: committed: the plan says the gate allows `open_in_memory` in test code; `check-datei-no-fs.sh` now leaves
  test code out of both rules (filesystem and `Connection::open`), since the moved integration tests keep models in
  temporary directories, read the engine's sources and open raw connections to inspect or corrupt a model.
  Production code is held as before. Alternative: rewrite ~50 tests to inspect through `IrDb`. 80cbc69b.

## Side findings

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

## Owner decisions

- none
