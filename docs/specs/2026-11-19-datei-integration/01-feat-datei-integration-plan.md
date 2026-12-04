---
title: "feat: bring DaTEI into the Access Area and serve Keller (083C) from it, hidden, on stage"
type: feat
date: 2026-11-19
author: "Balduin Landolt"
status: reviewed(6)
repository: dasch-swiss/dsp-repository
repositories:
  - name: dsp-incubator
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-incubator
  - name: dsp-repository
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository
  - name: ops-deploy
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/ops-deploy
linear: DEV-7934
linear_project: integrate-da-tei-into-dsp-repository-bb143927be74
---

# feat: bring DaTEI into the Access Area and serve Keller (083C) from it, hidden, on stage

## Overview

DaTEI, the TEI edition presenter prototyped in `dsp-incubator/da-tei`, moves into dsp-repository as the Access Area's third capability (ADR-0009). Only the reading side moves: the engine, the Rebuild that builds a project's read model, and the presenter. The configurator stays in the incubator and, once the move is done, builds against a vendored copy of the moved crates, so there is one copy of DaTEI's engine. The first project served is the Keller edition (eHKKA, 083C), hidden, on stage, so its polish (P-DEV-417) happens on the deployment the project will review.

The decisions are recorded in DEV-7934 (*Decided 2026-11-19*), refined while planning (*Proposed Solution*), and revised for the VRE bridge as built, the project theme and DaTEI's growth in the incubator (*Revision*, below). The work ships as:

| Phase | Repository | Pull request | Linear |
|---|---|---|---|
| 0 | dsp-incubator | DaTEI reads a project's files by name, through a layout and an optional manifest | DEV-7549 (prerequisite) |
| 0b | dsp-incubator | DaTEI reads a project's files by logical path; the manifest leaves the engine | DEV-7549 (prerequisite) |
| 1 | dsp-repository | ADRs and CONTEXT files rewritten for the decisions | DEV-7934 |
| 1b | dsp-repository | ADRs and CONTEXT files follow the revision | DEV-7934 |
| 2 | dsp-repository | DaTEI's ports, core, store and store-build crates under Bazel | DEV-7549 |
| 3 | dsp-repository | DaTEI's web and server crates, moved, with hidden projects honoured | DEV-7549 |
| 3b | dsp-incubator | The configurator builds against the vendored DaTEI crates | DEV-7937 |
| 4 | dsp-repository | Activation in the background, one project at a time, read models on disk | DEV-7574 |
| 5 | dsp-repository | `media` serves DaTEI's port; `access-server` compresses and mounts DaTEI at `/datei` | DEV-7574 |
| 6 | dsp-repository, ops-deploy | Image, CI and deployment wiring | DEV-7935 |

In dsp-repository, Phases 1 to 6 are one stack of single-commit pull requests on `main` (which has dsp-repository#606: rusqlite 0.40, deadpool-sqlite 0.14, Rust 1.95), one phase per pull request (`docs/src/git-conventions.md`, *One PR, several commits, or a stack*), managed with `gh stack`, as the Bazel migration's plan did. `docs/specs/README.md` asks for phases as commits within a pull request; here each phase is a change a reviewer judges on its own (docs, a move, new behaviour, wiring), and the stack keeps each pull request small enough to review. Phases 0, 0b and 3b are one pull request each in dsp-incubator; Phase 6 adds one pull request in ops-deploy.

Target: P-DEV-396.

## Revision

The plan was revised against both repositories as they now are. What changed, and who decided it:

| # | The plan said | It now says | Decided by |
|---|---|---|---|
| R1 | Files flat in `MEDIA_DATA_DIR/<shortcode>/`, a Ready token holding the as-of time, inputs "made with a DaTEI page" and shipped in the bridge's image | The bridge as built: one generation per refresh, `<sc>/<generation>/…`, made current by replacing `<sc>/.ready`; the inputs are files under `areas/deposit/vre-bridge/inputs/<SC>/`, copied into each generation | What landed (`shared-stand-in`, `vre-bridge`, `media/CONTEXT.md`) |
| R2 | `DateiFiles::file(shortcode, name)`; a wrapper binds it to one shortcode | `DateiFiles::project(shortcode)` returns a `FileSource` pinned to the generation current when it is created | Dominique (B1) |
| R3 | `ProjectFiles` in DaTEI's engine reads `file-manifest.json` and maps logical paths to stored names | `media`'s adapter reads the manifest in the pinned generation; DaTEI reads files by logical path only (Phase 0b) | Dominique (B6) |
| R4 | Five Rebuild steps; the Rebuild calls no rendering code | Six steps: navigation is prepared in the Rebuild; its table painting moves to `datei-core` as pure functions, its reads to `datei-store` | Dominique (B2) |
| R5 | `shared_datastar` gains `.form()` | `shared_datastar` has `Get::form`; it gains a builder for each DaTEI action it does not cover | Dominique (B3) |
| R6 | Project names: not covered (the incubator reads a `--labels` file) | DaTEI asks a port for a project's name, DPE's project metadata answers it, the shortcode is the fallback | Dominique (B4) |
| R7 | New data by restart; "restarts are routine" | Restart-only stays ADR-0009's interim deviation, ending with DEV-7938; restarts are not a refresh mechanism (ADR-0012) | Dominique (B5) |
| R8 | DEV-7937 (vendoring) out of scope; two engine copies during the polish | Phase 3b: the configurator builds against the vendored crates | Dominique (B7) |
| R9 | Equivalence shown on the Rebuild fixture only | Plus: read models of Keller and the Bibles compared table by table (Phase 2), `tei-compare` of their pages (Phase 3), the testcorpora tests against the moved crates (Phase 3b), a browser check on Keller (Phase 5) | Dominique (B8) |
| R10 | The presenter compresses its own responses | One compression layer in `access-server` for DPE, CPE and DaTEI | Dominique (B9) |
| R11 | — (no theme) | A project's theme in `datei.toml` reaches the read model; `{base}/{sc}/theme.css` and `{base}/{sc}/logo.svg` are project routes; fonts stay under `{base}/_static/fonts/` as ADR-0009 decides | Dominique (B10 and the theme requirement) |
| R12 | An unlisted shortcode answers 404; a hidden project's prefix always carries `X-Robots-Tag` | A project without a Ready token is an *Unknown project* (404, `no-store`, no robots header even when hidden); DaTEI's responses get the Access Area's baseline headers | What landed (DEV-7786, DEV-7499) |
| R13 | quick-xml bumped in Phase 2 | DaTEI already reads TEI with quick-xml 0.41; Phase 2 raises the `crate.spec` and drops the two advisory ignores | What landed (incubator) |
| R14 | Phase 3 file and route lists as of the first draft | DaTEI's growth in the incubator: 15 viewer files on `&Connection`, two fragment endpoints, `/{sc}/{view}/units`, no `/search/help`, `chrome.css`, the configured header, finder chips, toggles, reference links, one test binary per crate | What landed (incubator) |
| R15 | H1, H7 open; H2 for dev, stage and prod; H6 puts Keller on the allowlist after hiding is deployed | H1 and H7 answered by the bridge; H2 answered for stage (a read-write mount at `/var/lib/access/db`), open for prod; dev has no repository deployment; Keller is on stage's allowlist and waits for its inputs | What landed (ops-deploy) |
| R16 | `FileSource` has one method, `file(name)`; the project's own documents are read through it by fixed name, so their names are reserved for the edition's files | `FileSource` serves the project's own documents through their own methods, `layout()` (and, in dsp-repository, `configuration()` for `datei.toml`), and the edition's files through `file(&LogicalPath)`; no file name is reserved | Dominique (Phase 0b review) |

## Problem Statement / Motivation

The Keller edition must be shown to its project as it will run in production: served by DaTEI from dsp-repository, not by the incubator's showcase, early enough for its polish to happen on stage (P-DEV-417).

DaTEI today is a separate service with its own binary (`tei-serve`), a prebuilt SQLite snapshot shipped in its image, projects found by scanning for those snapshots, and activation before the port is bound. Each conflicts with dsp-repository's rules: one crate per role (ADR-0003), read models rebuilt from empty and never shipped (ADR-0008, ADR-0009), deposited files by shortcode and name (ADR-0012), and activation after the bind, so one capability cannot hold up the Access Area.

Over time, edition pages are to be set up by RDU, not by developers: a project gets DaTEI pages when its configuration arrives, with no code or infrastructure change.

## Proposed Solution

**Data path.** A project's files reach the server through the VRE: RDU uploads them (for Keller, to a VRE test server, DEV-7921), and the VRE bridge (`areas/deposit/vre-bridge/`, a background task in `deposit-server`) downloads the project's text files without credentials, so only what the VRE serves publicly arrives. Each refresh writes a new **generation** of the project's directory under `media`'s root, `<root>/<sc>/<generation>/`, and makes it current by replacing the project's **Ready token**, `<root>/<sc>/.ready` (`shared-stand-in`: `read_token`, `generation_dir`, `known_projects`). A generation holds the downloaded files under their **stored names** (the VRE's internal file names), `file-manifest.json`, `access-rights.json`, and the project's shipped inputs: `datei.toml`, `file-layout.xml` and `file-mapping.json`, which live in the repository under `areas/deposit/vre-bridge/inputs/<SC>/` and change with a `deposit-server` release. A failed refresh refuses only that project and leaves its last good generation current. Images stay in the VRE and are served as IIIF by its Sipi. DaTEI reads its inputs only through its port, which `media` implements; it never reads `media`'s directory and knows nothing of the bridge.

**Port.** DaTEI's port in dsp-repository is the trait `DateiFiles` in `datei-ports`, keyed like CPE's `DepositedFiles`:

- `projects()`: the projects `known_projects` returns whose current generation holds DaTEI's configuration under its fixed name, `datei.toml`. A project gets DaTEI pages when its configuration arrives; nothing else registers it. This is the listing of projects ADR-0012 allows; the port lists no files.
- `project(shortcode)`: a `FileSource` for one project, pinned to the generation current when it is created. Every file it serves comes from that generation, so a Rebuild never mixes two refreshes. `projects()` and `project()` may see different generations (a refresh between them); a `project()` that answers `UnknownProject`, or a pinned generation without `datei.toml`, fails that project, as any unreadable input does.

**Within a project.** `FileSource` serves the project's own documents through their own methods, `layout()` for `file-layout.xml` and `configuration()` for `datei.toml`, and every file of the edition through `file(&LogicalPath)`, by its **logical path** (its path in the edition's own directory tree, with spaces, umlauts and all), whole or refused, with *not found* distinct from *unavailable*. The documents are not files of the edition, so no file name is reserved for them. The configurator's directory adapter implements it for one project root (without `configuration()`, as the configurator keeps its configuration in its database: the incubator's trait has `layout()` and `file()`); in dsp-repository `media`'s adapter implements it for one pinned generation and maps each logical path to its stored name through the generation's `file-manifest.json`, refusing a layout entry the manifest does not hold, an `iiif` entry where a file is expected, a duplicate key or stored name, and an unknown manifest format or version (`media/CONTEXT.md`, *Serve DaTEI*). `file-layout.xml` lists every file of the edition by logical path and **role** (edition, odd, css, driving-file, toc); its SHA-256 values are advisory, and a mismatch is a warning naming the file. Logical paths stay DaTEI's identity for files, so cross-references, ODD includes and durable ids are unchanged. Stored names and their rule (CPE's strict name check) belong to `media`.

`datei.toml` is a `ConfigDoc` in the format the configurator's `backup` writes. It carries the project's **theme** (`[project.theme]`: token overrides, bundled font families, a logo SVG, a home URL and the theme's own CSS, written against the chrome contract's fingerprint), kept as written; the Rebuild stores it with the rest of the configuration.

**Crates (Phases 2, 3).** The engine is split into ADR-0003 roles: `datei-ports`, `datei-core`, `datei-store`, `datei-store-build`, `datei-web`, `datei-server`. `datei-web` reads through `datei-store`, the edge `cpe-web` has on `cpe-store`; the viewer's raw SQL moves into `datei-store` functions over a handle type, so `datei-web` never names `rusqlite`. `datei-store` holds the database type `IrDb` (opening, pragmas, schema, reads, and the one write that finishes a built model) and the read-only pool; `datei-store-build` holds what writes. The presenter's own SQL (search with its query deadline, index pages, finders, the unit list) stays in `datei-server` for now; moving it into `datei-store` joins DEV-7939. `tei-serve` goes away; `datei-server` is a facade that `access-server` mounts. The edges: `datei-core` → {ports}; `datei-store` → {core, ports}; `datei-store-build` → {core, ports, store}; `datei-web` → {core, store} (and `store-build` for test seeding only, `testonly`); `datei-server` → {core, ports, store, store-build, web}. The Rebuild's navigation step paints table rows with `datei-core`'s pure painting over data `datei-store` reads, so `datei-store-build` names no rendering crate.

**One engine copy (Phase 3b).** Once the crates are here, the incubator's configurator builds against a pinned, read-only copy of them, with Cargo manifests the incubator owns (DEV-7937), as its CPE does. A configuration or theme the configurator previews then renders the same here.

**Project names.** DaTEI asks a port, `ProjectNames` in `datei-ports`, for a project's name; DPE's project metadata answers it, and DaTEI shows the shortcode when there is none (ADR-0003: names cross a capability boundary through a port). A new DPE store crate, `dpe-store`, implements it (H8), the one capability-to-capability dependency ADR-0003 permits.

**Hidden and Unknown projects.** `access-server` reads `ACCESS_HIDDEN_PROJECTS` once and hands the set to each presenting capability, and `areas/access/CONTEXT.md` lists the obligations for a hidden project, which DaTEI takes on in Phase 3 as CPE has. For DaTEI, an *Unknown project* is a shortcode `projects()` did not list at discovery (no Ready token, or no `datei.toml` in its generation); one that appears later stays Unknown until the next activation. It answers 404 with `Cache-Control: no-store`, without `X-Robots-Tag` even when hidden. Keller is hidden by `ACCESS_HIDDEN_PROJECTS`' default `0803,083C,086A` in every environment.

**Change.** New or changed data reaches DaTEI through `media`'s port, never through the folder: `media` announcing a new generation and DaTEI rebuilding the one project named, keeping its previous model while it does, is DEV-7938. Until then, a restart picks new data up (ADR-0009's interim deviation).

**Activation (Phase 4).** `access-server` binds and reports healthy at once. Once CPE's first activation has ended (or at once when CPE is not mounted, and also when CPE's activation panicked), DaTEI asks its port for projects and, one at a time, builds each read model from empty into `DATEI_READ_MODEL_DIR`. Every DaTEI route answers 503 with `Retry-After` until discovery has run; then a project answers 503 until its model is ready, and a project that fails answers 503 alone. After a build, the project's views, search, index pages, finders, name and theme are loaded with its model, from the model and the name port only: no file is read after the build. The name is read once per build, so a name DPE gains later shows after the project's next build. After a restart DaTEI's projects are away until rebuilt (about 4.5 minutes for Keller). Keeping models across restarts and swapping them is DEV-7938, before prod.

**Mount (Phase 5).** `access-server` nests DaTEI's router at `DATEI_BASE`, as it nests CPE's, (`/datei` in the image): pages at `/datei/<shortcode>/…`, the project's `theme.css` and `logo.svg` at `/datei/<shortcode>/theme.css` and `/datei/<shortcode>/logo.svg`, static files and the self-hosted fonts at `/datei/_static/…`, no overview at `/datei/`. `access-server` adds the Access Area's baseline headers and compresses responses for DPE, CPE and DaTEI with one layer. Telemetry stays under `access-server`'s identity, spans named after the matched route.

**Deployment (Phase 6).** The image carries DaTEI's environment; ops-deploy gives the stage container `DATEI_READ_MODEL_DIR` below its read-write read-model mount (`/var/lib/access/db`) and enough memory for one rebuild; prod follows when it has such a mount (H2). There is no repository deployment on dev. Which DaTEI projects reach a server is the bridge's allowlist; Keller is on stage's and arrives once its inputs ship (H6).

**Polish on stage.** Configuration, theme and CSS changes reach stage as new shipped inputs (a `deposit-server` release), the bridge's next refresh, and an `access-server` restart. If many arrive, Balduin and Dominique batch them by hand; no tooling for it is planned.

## Alternative Approaches Considered

- **A listing of a project's files on the port.** Rejected: the layout names every file with its role, and the media-minimum plan's reason against listings holds. The port lists projects only.
- **`file(shortcode, name)` on the port, pinned by the server's wrapper.** Rejected (R2): the pin to one generation is then a wrapper's convention, not part of the contract every adapter passes.
- **The manifest join in DaTEI's engine, as Phase 0 built it.** Rejected (R3): it is code for one backend's storage, which no incubator project uses; the adapter already resolves the generation and holds the stored-name rule.
- **Projects listed per deployment (`DATEI_PROJECTS`) or as committed project folders.** Rejected: every new edition would need a developer or an infrastructure change, while edition pages are to be set up by RDU.
- **Port by content hash, as in the incubator before Phase 0.** Rejected: dsp-repository serves files by name (ADR-0012); strict hashes would refuse every file edited in the VRE.
- **`file-layout.xml` carries the stored names.** Rejected: it would need regenerating whenever a file is re-uploaded and gets a new internal name. The mapping by IRI survives re-uploads.
- **Join on original file names.** Rejected (P-DEV-301 discovery): the VRE keeps base names only, and they are not unique. The mapping by IRI replaces it.
- **`projects()` and `datei.toml` in the incubator too.** Rejected: the configurator keys projects by a project id and keeps its configuration in its database, so the incubator gets only the per-project `FileSource`.
- **Ship the prebuilt database, or rebuild before the bind.** Rejected: ADR-0009 rejects the shipped snapshot, and a rebuild before the bind would hold up DPE and CPE for minutes.
- **Keep one `datei-engine` crate.** Rejected: ADR-0003's one crate per role. Views over plain structs, with no `web` → `store` edge, and the presenter's SQL moved out of `datei-server`, is the cleaner shape but touches all rendering and search: DEV-7939.
- **Navigation prepared in `datei-server` after the build, or `datei-store-build` → `datei-web` for it.** Rejected (R4): the first leaves the Rebuild's read model incomplete, the second breaks the edges ADR-0009 enforces.
- **Project names from `datei.toml` or a labels file.** Rejected (R6): a second name beside DPE's, kept by hand.
- **DaTEI's own compression layer.** Rejected (R10): one layer in the host serves the whole Access Area.
- **Fonts at `{base}/fonts/`, as the incubator serves them.** Rejected (R11): ADR-0009 puts static files and self-hosted fonts under `{base}/_static/`.
- **Merge DaTEI's base-prefixed routes into DPE's router, with no fallback.** Rejected: a path under a project's prefix that matches no DaTEI route (including `{base}/{project}/`) would fall through to DPE's fallback, without `X-Robots-Tag` for a hidden project; and a catch-all route beside DaTEI's one-segment routes is refused by axum's router (matchit 0.8.4 rejects `/src/{*filepath}` beside `/src/{file}`). DaTEI is nested with its own fallback instead. Unlike CPE, whose router is a single fallback, DaTEI's pages are routes, so they keep their route template as span name without CPE's response-extension workaround; only unmatched paths get a bare one.
- **DaTEI's lint rules in `clippy.toml`.** Not possible per crate: rules_rust's clippy aspect reads one `clippy.toml` for the whole build. A gate script enforces them instead.

## Technical Considerations

**Dependencies.** `main` has rusqlite 0.40, deadpool-sqlite 0.14 and Rust 1.95. DaTEI also needs rusqlite's `hooks` and `cache` features (the `crate.spec` takes the union), quick-xml 0.41 with `serialize` (it reads TEI with it), and the new crates `lightningcss` (1.0.0-alpha.71) and `cel` (=0.14.3, exact), approved in DEV-7934 with follow-ups DEV-7940 and DEV-7945, and `parcel_selectors` (0.28.2), which the theme's CSS check uses beside `lightningcss`. None of the three new crates has been built under Bazel's musl transition: Phase 2 checks that before any code is copied, and stops if it fails. `jsonschema` (a theme test) enters only `testonly` targets; `ureq`, today a normal dependency of the presenter for `serve/reproduction.rs` and `tei-compare`, enters only `testonly` targets once the reproduction moves as a `testonly` helper. Both already have a `crate.spec`. `access-server` gains tower-http's `compression-gzip` and `compression-br` features (its tower-http features today: `cors`, `fs`, `set-header`, `trace`).

**Lint rules.** A gate script in `just check` refuses `std::fs`, `std::path::Path` filesystem calls and `std::process::Command` in `datei-ports`, `datei-core` and `datei-store-build`, and `Connection::open` outside `IrDb`, with a negative test. Filesystem work (the read-model directory, the swap, the marker, start-up cleanup) lives in `datei-server`; the SQL steps that finish a model (checkpoint, journal mode) are an `IrDb` method in `datei-store`. `check-capability-deps.sh` gains a ban on database crates in the `web` role (for every capability if the existing crates already pass, otherwise for DaTEI's), so `datei-web` and `datei-core` never name `rusqlite`, and names `store-build` as a role of its own. `datei-server` may name `rusqlite`, for the presenter's SQL, until DEV-7939.

**Port and errors.** `datei-ports` is std only (ADR-0003). `PortError` follows `cpe_ports::FilesError`: a hand-written enum with typed fields, `UnknownProject { shortcode }`, `NotFound { path: Option<LogicalPath> }` (`None`: the layout or the configuration, which have no logical path; the caller names the document), `Unavailable { path: Option<LogicalPath>, source: Box<dyn Error + Send + Sync> }`, `Display` that quotes paths with `{:?}` (a logical path may hold a line break, which then cannot forge a log line), and `source()`. One convention for both error types: `Display` does not repeat what `source()` returns. `Unavailable`'s source may carry a filesystem path: logged, never rendered. `Shortcode` and `LogicalPath` are newtypes whose constructors are the only validation point, with a private field and `as_str()`; `Shortcode` accepts upper-case hexadecimal only, and the hidden set is a `BTreeSet<Shortcode>`, so the set, the state map and the robots check compare one form. Layout failures are a separate `ProjectFilesError` in `datei-core`, which carries the logical path and wraps a `PortError` through `source()`. The traits are synchronous, `Send + Sync` and dyn-compatible: `DateiFiles::project(&self, &Shortcode) -> Result<Box<dyn FileSource>, PortError>` and `FileSource`'s `layout()`, `configuration()` and `file(&LogicalPath)`, no generic methods, with a compile-time check taking `&dyn DateiFiles`, `&dyn FileSource` and `&dyn ProjectNames`. `ProjectNames` (`name(&Shortcode) -> Option<String>`) is declared in `datei-ports` beside `DateiFiles`, with its own fake.

**Read model on disk.** The file handling follows the configurator's `rebuild_in_place` and `replace_database` (`crates/da-tei/src/rebuild.rs`, `replace.rs`). Being filesystem work, it moves into `datei-server` (the host crate, which owns start-up), not into `datei-store-build`, whose Rebuild writes only through `IrDb` to the path it is given:

- `<shortcode>.building.sqlite` is created with `create_new` (O_EXCL), built with `IrDb` (WAL, `temp_store=MEMORY` as today), checkpointed with `wal_checkpoint(TRUNCATE)` whose result must be `(0, 0)`, switched to `journal_mode=DELETE`, and closed; then no `-wal`/`-shm` may remain.
- The file is `fsync`ed, renamed to `<shortcode>.sqlite` in the same directory (one filesystem, never across mounts), and the directory is `fsync`ed.
- A drop guard deletes the building file and its sidecars on every exit before the rename; the writer is dropped before the guard runs (the guard is declared before the writer, since locals drop in reverse order), and the guard's `Drop` logs and never panics.
- Readers open the finished file read-only without create (`mode=ro`, `immutable=1`, as the incubator opens its published rollback-mode snapshot, its directory percent-encoded in the `file:` URI), with `query_only` (new; the incubator does not set it) and the memory map the incubator's read pool sets (`mmap_size`), both set per connection in a `post_create` hook, a pool size and a checkout timeout (deadpool's default waits forever; the pool is built with `Runtime::Tokio1`, without which every checkout fails). The pool opens lazily, so the swap checks out one connection first: a missing model is an error and answers 503, never an empty database. `immutable=1` must not survive into DEV-7938, which replaces files under open pools.
- The WAL can grow to several GB before the checkpoint; Phase 5 measures the peak, and H2 is sized from it.

**Start-up and the marker.** Models are rebuilt at every start, so start-up deletes every top-level file matching DaTEI's exact name pattern (`^[0-9A-F]{4}\.(sqlite|building\.sqlite)(-wal|-shm|-journal)?$`), regular files only, never following symlinks or recursing. A build writes `<shortcode>.rebuilding` (holding an attempt count and a start time, written through a temporary file and a rename, so a surviving marker is rewritten rather than refused) and removes it on success, on failure and on a caught panic (outside the unwound closure). On shutdown, `activate` stops at the next cancellation check (between projects, between Rebuild steps, and between files within a step), deletes the build's files and the marker, and returns. A marker survives only when the process dies (an out-of-memory kill, a `SIGKILL` after the stop grace); at start, a project whose marker shows two interrupted builds in a row is marked failed and skipped, with a log line naming it and how to clear it, so a crash loop ends and a single interrupted deploy does not disable a project. `activate` runs once per process; a second call is refused and logged.

**Per-project state.** One value under one `std::sync::RwLock`, `Discovery::NotRun` or `Discovery::Ran(HashMap<Shortcode, ProjectState>)`, so no reader sees discovery done with the map not yet filled; `ProjectState` is `Pending`, `Ready(Arc<Project>)` or `Failed` (the reason is logged, not stored: nothing reads a stored one), where `Project` bundles the read model with what the presenter loads per project today (published views, search, index pages, finders, the validated theme) and the project's name, matched exhaustively. the lock is never held across `.await` (`clippy::await_holding_lock` on) or a build: the builder works on its own data and takes the write lock only for the final swap; a request clones the `Arc` and drops the guard before checking out a connection. Lock poisoning is tolerated (`unwrap_or_else(PoisonError::into_inner)`, as `cpe-server`). The release profile must keep unwinding (no `-Cpanic=abort`), since `catch_unwind` relies on it; panics are caught with `catch_unwind(AssertUnwindSafe(..))` and their payload downcast to `String` or `&str` for the log, as `serve.rs`'s `app` does. Tokio's runtime waits for `spawn_blocking` tasks at drop, so `access-server` exits only once `activate` returns: the cancellation flag is what lets a shutdown end during a build.

**Reads off the async workers.** `datei-store` offers a `ReadModel` that opens the read-only pool, checks out under a timeout, runs every read inside `interact` (its own threads) and maps an `interact` panic to an error; `datei-web` names no `rusqlite` or `deadpool-sqlite`, test targets included; `datei-server` maps that error to a status (`InteractError::Panic` and `Cancelled`: a logged 500, never retried). `rusqlite::Error` stays out of `datei-store`'s public error type (an opaque error with a kind), so the ban on database crates in `web` holds at the type level. The viewer reads while it renders, so a page renders inside `interact` and returns its markup; the checkout timeout does not bound render time, so the progress-handler deadline the presenter's search uses applies to page reads as well. A slow DaTEI query cannot stall DPE or CPE (`docs/src/cpe/operations.md`, *Response times*).

**Configuration.** An empty `DATEI_BASE` leaves DaTEI unmounted, checked by the host as for `CPE_BASE`. A base equal to or under `/dpe`, `/healthz`, `/telemetry`, `/ark:` or CPE's base is refused, logged, and leaves DaTEI unmounted. DaTEI creates `DATEI_READ_MODEL_DIR` if it is missing, then checks it by writing and removing a probe file, as `editor-store`'s preflight does; a refused or unwritable directory makes every DaTEI route answer 503, logged at start.

**Mount and 503.** DaTEI's router registers its routes without the base and ends in its own fallback (DaTEI's 404); `access-server` nests it at `DATEI_BASE`, as it nests CPE's. Every path under the base is therefore DaTEI's: the 503 before discovery and for a pending or failed project, the Unknown project's 404 and the robots header come from one gate middleware on DaTEI's router (`Router::layer`, not `route_layer`, so it covers the fallback), which reads the project state once per request and hands a ready project to the handler as an `Extension(Arc<Project>)`; a hidden project's prefix carries `X-Robots-Tag`, including `{base}/{project}/`, `theme.css`, `logo.svg` and unmatched deeper paths; an Unknown project answers 404 with `no-store` and no robots header. The project page is `{base}/{project}`; nothing redirects. Links keep using the base as today. `_static` is registered as `_static/{*path}`. A shortcode is four hexadecimal digits, so `_static` can never be one; `theme.css` and `logo.svg` are reserved view names, as `search` and `index` are. `access-server` builds and catches CPE's and DaTEI's mounts separately, each on a clone of the router before it, so a panic in one leaves the other serving.

**Hidden projects.** DaTEI keeps the obligations of `areas/access/CONTEXT.md` for the set `access-server` hands it: `X-Robots-Tag: noindex, nofollow` on every response under a hidden project's prefix (a layer, as `cpe-server`'s `robots_for_hidden_projects`; the 503 before discovery and an Unknown project's 404 are exempt), the robots meta tag in every page shell, no overview listing it, and otherwise the same answers. "Hidden" is not access control.

**Fragments.** DaTEI's two fragment endpoints (`/{project}/search/popover` and `/{project}/{view}/units`) answer `text/html` with `datastar-selector` and `datastar-mode` headers, not server-sent events as ADR-0004 describes; the move keeps them, and ADR-0009 records the deviation. Their Datastar actions (`get`, `scoped_submit`, `option_switch`, `submit_with_focus`, `unit_list`; built in `datei-web` and, for search, index pages, finders and the unit list, in `datei-server`) are built with `shared_datastar` (the repository's `check-datastar-attributes.sh` refuses hand-built `@get(` strings). `unit_list`'s appended expression is `Get::plus_js`, which exists; `shared_datastar` gains builders for `option_switch`, `scoped_submit` and, unless a stable `id` already keeps focus through Datastar's morph, `submit_with_focus`, each taking JavaScript only as `&'static str`. Its encoded path also encodes a line break (`%0A`, `%0D`), which a single-quoted JavaScript literal cannot hold. Datastar attribute names holding a `.` are quoted in Maud, and keys use `:` (`data-on:click`), since a `-` key is silently inert. The edition body keeps its `data-ignore` container, which stops Datastar from reading deposited `data-*` attributes.

**Theme.** A theme restyles DaTEI's chrome only, never the edition's text, through the chrome contract (`chrome_contract`: tokens, parts, states, a fingerprint). Validation (`chrome_theme::validate`) checks each field on its own and keeps what is valid; one malformed field never fails the configuration. The theme's CSS is parsed and written back with `lightningcss` and `parcel_selectors`; resource loads (`url()` other than `data:`, `image-set()`, `src()` and the like), `@import`, `@layer`, viewport `@media` and selectors reaching into the edition's content are removed and reported. The logo is sanitised to an allow-list of SVG elements (`svg_sanitise`) and served as an `<img>`. A theme loads only bundled fonts, from `{base}/_static/fonts/`. `theme.css` is linked with its digest as `?v=` and served `immutable` with a weak ETag (`W/"<digest>"`, since compression changes the bytes but not the ETag), answering a matching `If-None-Match` with 304 that carries `ETag` and `Cache-Control` (CPE's `if_none_match_hits` handles lists, `W/` and `*`, and is copied, being crate-private); a `?v=` that is not the current digest (a page from before a rebuild) is answered `no-cache`. A changed theme gets a new digest when its project is next built. The theme's CSS is only ever served as `theme.css`, never inlined into a `<style>`, and the logo only as an `<img>`; the sanitiser parses and re-serialises the SVG. A theme whose fingerprint is not the contract's is a break, so `theme-check` runs against the DaTEI the server runs (one copy after Phase 3b).

**Security.** DaTEI renders HTML from deposited TEI, applies a project's CSS (root-relative `url()` refused via `lightningcss`) and theme, serves a deposited SVG logo, and evaluates `cel` display conditions from the deposited configuration. `eng.yaml` gets the security reviewer on `areas/access/datei/store/**`, `server/**` and the `datei-core` files that hold `chrome_theme` and `svg_sanitise`, as CPE has for its store and server. Static files and the logo are served from a fixed table or route with `X-Content-Type-Options: nosniff` and the asset policy CPE sends on its SVGs, `default-src 'none'; style-src 'unsafe-inline'; sandbox` (CPE's `ASSET_CSP` is crate-private and `datei-server` names no CPE type, so an `access-server` test compares the two headers); every other response gets the Access Area's baseline headers from `access-server`, which keep a response's own header. Fonts and `theme.css` keep their immutable cache policy, `style.css` and `datastar.js` do not. Path-traversal tests and the never-echo-the-path rule are copied from CPE. The page policy restricts no script, so the TEI renderer's escaping is the defence against script in deposited data: tests render deposited `<script>`, `on*` attributes and `javascript:` in `@target`/`@ref`. `cel` conditions from the deposited configuration are compiled at build, with their size and nesting bounded. Rights per file are not carried yet (DEV-7934, decision 7a).

**Accessibility.** No control or view changes: the presenter's pages move as they are (Phase 3 proves it with the golden crawl), apart from the base path, static file locations and the robots meta tag. The incubator's ADR-0004 audit (DEV-7573) is re-checked with `eng:test-browser` in Phase 5. While ADR-0004 asks every surface's journeys to run with JavaScript disabled as well as enabled, the check runs both and ADR-0009 keeps its deviation for the missing suite; if ADR-0004 is rewritten to JavaScript on only (dsp-repository#663), the check runs with JavaScript on, and what crawlers read (pages, links, robots header and meta) is checked with plain requests.

**Formatting.** `just check` runs maudfmt and the repository's rustfmt over every file. Moved code is formatted with `just fmt` once copied; the diff is not line-comparable with the incubator, and the golden crawl proves behaviour. `@match` scrutinees inside `html!` are bound with `@let` first, and `html!` passed as a call argument moves into a `let` or helper (`dasch-specs/learnings/best-practices/maudfmt-adoption-no-check-mode-and-clippy-gotchas.md`).

### Reviewers

Each phase review uses, as the diff warrants: `eng:review:rust-reviewer`, `eng:review:consistency-reviewer`, `eng:review:dune-reviewer`, `eng:review:maud-datastar-reviewer` (web, server, `shared/datastar`), `eng:review:security-reviewer` (store, server, theme and SVG sanitising, `media`), `eng:review:ivan-reviewer` and `eng:review:accessibility-reviewer` (web), `eng:review:devops-reviewer` (BUILD files of the server, CI, ops-deploy, the incubator's vendoring), `eng:review:observability-reviewer` (`serve.rs`, span naming, activation logs).

## Implementation Phases

#### Phase 0: DaTEI reads a project's files by name, through a layout and an optional manifest (dsp-incubator)

One pull request, squashed to one commit after a rebase on `origin/main` (`CONTRIBUTING.md`). The configurator keeps working on its project directories.

### dsp-incubator

- [x] `FilePort` (`da-tei/crates/datei-engine/src/files/port.rs`) is replaced by `FileSource`: `file(&StoredName) -> Result<Vec<u8>, PortError>` and a provided `read_text` that moves the bytes into a `String` without copying; `layout()` and `bytes(&ContentHash)` are gone
- [x] `PortError` is the final enum `NotFound`, `RefusedName`, `NotUtf8`, `Unavailable(Box<dyn Error + Send + Sync>)`, each naming the stored name; `NotInLayout`, `MissingBytes` and `HashMismatch` are gone
- [x] `StoredName` accepts any relative name that cannot escape the project (no `..` segment, no leading `/`, no `\`, no NUL); its constructor is the only validation point
- [x] `ProjectFiles` (engine, `files/`) opens a project through a `FileSource`: it reads `file-layout.xml` and, when present, `file-manifest.json`, and finds each layout entry's stored name by its key
- [x] `ProjectFiles` answers `read(&LogicalPath)`, `read_text(&LogicalPath)`, `entries(role)`, `contains(&LogicalPath)` and `layout()` (for upload's collision check, `web/handlers.rs:1616-1625`)
- [x] `ProjectFilesError` carries the logical path and covers layout, manifest and join failures
- [x] The manifest parser reads `{"format": "file-manifest", "version": 1, "files": […]}` with `stored` and `iiif` entries, and refuses another format or version; `iiif` entries are parsed and kept for later use (nothing renders them yet, DEV-7895)
- [x] A manifest that is `NotFound` means stored names equal logical paths, logged at info; an `Unavailable` or unparseable manifest is an error
- [x] A layout entry the manifest does not hold is an error naming the logical path; a manifest entry the layout does not list is ignored
- [x] Two manifest entries with the same key, or the same stored name, are an error naming both; a layout entry whose manifest entry is `iiif` rather than `stored` is an error naming the key
- [x] `FileLayout::parse` accepts an entry without `idno type="sha256"`; `ProjectFiles` checks a present hash over the bytes it read, and a mismatch logs a warning naming the logical path and both hashes
- [x] `MemoryFiles` implements `FileSource` by stored name; `insert(path, role, bytes)` keeps its signature, records the layout entry and serves `file-layout.xml` serialised from its entries
- [x] `rebuild.rs` reads through `ProjectFiles`: editions, driving files and TOCs by logical path, ODD and CSS entries by role
- [x] The Rebuild stamps `source_files.content_hash` for ODD and CSS from the bytes it read (`rebuild.rs:313-326`)
- [x] The ODD chain (`odd/parser.rs`, `parent_odd`) checks a parent's existence with `ProjectFiles::contains`
- [x] Seeding (`pipeline.rs:788-908`) and `run_with_files` (`web/lifecycle.rs:215-240`, callers `web/handlers.rs:9021` and `10298`) take `&ProjectFiles`
- [x] The configurator's `DirectoryFiles` (`crates/da-tei/src/files/directory.rs`) implements `FileSource` for one project root: `file-layout.xml` at the root, every other name under `files/`; it no longer verifies hashes
- [x] Create and upload staging (`upload/create.rs:296-390`) keep their `MemoryFiles` for staged files and read the project's files through `ProjectFiles`
- [x] `load_artefact` (`files/artefact.rs:55-97`) reads through `ProjectFiles`
- [x] `print_dropped_artefacts` (`main.rs`) reads through `ProjectFiles`; with advisory hashes a changed artefact is offered as `--path`
- [x] Reload (`web/handlers.rs:2336-2382`) reads through `ProjectFiles`
- [x] The CLI `rebuild` (`crates/da-tei/src/rebuild.rs:61`) reads through `ProjectFiles`
- [x] `port_error_status` and `open_error_status` (`web/handlers.rs:10061-10068`) map the new errors; a missing or unparseable `file-layout.xml` keeps its 409 and the `write-file-layout` hint
- [x] `write_file_layout` keeps writing hashes
- [x] Test: an entry whose bytes changed loads, and the warning names the file (`tracing-test`)
- [x] Test: a manifest maps flat stored names to keys with a space, an umlaut and two files of the same base name in different folders; the Rebuild produces the same read model as without a manifest
- [x] Test: a manifest missing a layout entry fails, naming the logical path
- [x] Test: duplicate keys fail, naming both
- [x] Test: duplicate stored names fail
- [x] Test: an unparseable manifest, an unknown format or version, and an `Unavailable` manifest each fail
- [x] Test: `StoredName` refuses `..`, a leading `/`, `\` and NUL, and accepts a path with spaces and umlauts
- [x] Tests that asserted hash refusals or the removed variants are rewritten: `crates/da-tei/tests/directory_files.rs`, `seed_through_port.rs`, `cli_file_layout.rs` (the assertions that a changed artefact is offered as `--file` and that `toc.xml` no longer matches the file layout), `datei-engine/tests/file_port.rs`, `odd_chain_port.rs`, `rebuild.rs:223-253`, and the `files/layout.rs` tests
- [x] The reproduction fixture (`datei-test-support/src/rebuild_fixture.rs`) builds through the changed `MemoryFiles`
- [x] Docs: `docs/architecture/file-port.md` describes `FileSource`, `ProjectFiles` and the manifest; "dsp-repository serves an edition's files by hash" is gone
- [x] Docs: `docs/architecture/file-layout.md` describes advisory hashes
- [x] Docs: `docs/architecture/rebuild.md` describes reading through `ProjectFiles`
- [x] Docs: `da-tei/CLAUDE.md` and the `files/mod.rs` doc comment match
- [x] Run `just da-tei ci`; it passes
- [x] Before/after check: at the merge base, `just da-tei demo-bibles <scratch>/base/bibles-assets`; at the branch head, `just da-tei repro-bibles <scratch>/base`; `tei-compare` reports no difference
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 0b: DaTEI reads a project's files by logical path; the manifest leaves the engine (dsp-incubator)

One pull request, squashed to one commit after a rebase on `origin/main`. It undoes the part of Phase 0 that belongs to `media` (R3), so Phase 2 copies an engine without it. The configurator keeps working on its project directories.

### dsp-incubator

- [x] `FileSource` has `layout()` and `file(&LogicalPath)` in place of `file(&StoredName)` and its provided `read_text` (R16); `PortError` is `NotFound`, `NotUtf8` and `Unavailable`, each naming the logical path
- [x] `StoredName` and the `PortError::RefusedName` variant leave the engine (the configurator's `web/handlers.rs` matches it too); `LogicalPath` is the one name type the engine reads by
- [x] The manifest parser (`files/manifest.rs`), its `stored`/`iiif` entries and `MANIFEST_FILE_NAME` leave the engine; `ProjectFiles::open` reads the layout through `FileSource::layout()` and nothing else
- [x] `ProjectFilesError` loses `ManifestUnreadable`, `Manifest`, `NotInManifest`, `NotStored` and `ReservedName`; `RESERVED_FILE_NAMES` and `is_reserved_file_name` go, with the refusal in `storage/filesystem.rs`, their only production caller; `web/handlers.rs`'s `files_error_status` drops the removed variants; `da-tei/src/files/directory.rs` no longer names `StoredName` or `MANIFEST_FILE_NAME`
- [x] `ProjectFiles` keeps checking a present layout hash over the bytes it read, warning with the logical path and both hashes
- [x] `MemoryFiles` and the configurator's `DirectoryFiles` implement `FileSource` by logical path: the layout from `file-layout.xml` at the project root, every file under `files/`; an edition file at the logical path `file-layout.xml` is read like any other (tested at upload and in `directory_files.rs`)
- [x] Tests that only exercise the manifest, stored names or reserved names are removed, and the commit body lists them: `datei-engine/tests/file_port.rs`'s manifest cases, the unit tests in `files/name.rs` and `files/manifest.rs`, `datei-engine/tests/rebuild.rs`'s `a_manifest_of_flat_stored_names_rebuilds_the_read_model_of_the_logical_paths`, `da-tei/tests/directory_files.rs`'s two manifest tests, the manifest and reserved-name cases of `handlers.rs`'s `files_that_do_not_match_their_layout_or_manifest_are_a_409`, and the reserved-name tests in `create_project_tests.rs` and `file_layout_tests.rs`. The cases `media`'s adapter must keep are listed in Phase 5
- [x] The reproduction fixture (`datei-test-support/src/rebuild_fixture.rs`) builds through the changed `MemoryFiles`
- [x] Docs: `docs/architecture/file-port.md`, `da-tei/CLAUDE.md` and the `files/mod.rs` doc comment describe reading by logical path, with no mention of the manifest (`file-layout.md` and `rebuild.md` already describe neither)
- [x] Run `just da-tei ci`; it passes
- [x] Before/after check: at the merge base, `just da-tei demo-bibles <scratch>/base/bibles-assets`; at the branch head, `just da-tei repro-bibles <scratch>/base`; `tei-compare` reports no difference
- [x] Before/after check: Keller (083C), from the files and configuration H10 names, built with `da-tei rebuild` at the merge base and at the branch head, gives read models equal in every table, apart from named build-time columns
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 1: ADRs and CONTEXT files rewritten for the decisions (dsp-repository)

The first pull request of the stack, on `main`. Documentation only. ADRs are rewritten in place, with no amendment sections; the commit body records what each said before (`docs/adr/CLAUDE.md`). What Phases 2 to 6 build is written as `Not yet in code: … (DEV-nnnn)` lines, never as if built.

### dsp-repository

- [x] This plan is committed under `docs/specs/2026-11-19-datei-integration/`
- [x] ADR-0009: DaTEI's crates and roles, including `datei-store-build` (as ADR-0007 names it for CPE), and every edge as *Proposed Solution* lists them (`datei-web` → `datei-store`, `datei-store-build` → `datei-store`, `datei-server` → all, `datei-web` → `datei-store-build` for tests only), `IrDb` in `datei-store`, and the presenter's SQL in `datei-server` until DEV-7939
- [x] ADR-0009: the port (`projects()` by DaTEI's configuration, `file(shortcode, name)`), `datei.toml`, `file-layout.xml` and the manifest by fixed names, the Ready token, the file mapping as the contract between a DaTEI page and the bridge, logical paths as DaTEI's file identity and the manifest's keys, advisory hashes; it replaces "discovered as a CPE project is"
- [x] ADR-0009: activation in the background after the bind, one project at a time, into a writable directory; 503 per project until ready; a project fails alone; the marker; serving the old model during a rebuild is DEV-7938
- [x] ADR-0009: the mount (`DATEI_BASE`, `/datei`, `_static`, no overview, telemetry under `access-server`'s identity, DaTEI's own CSS) and the hidden-project obligations
- [x] ADR-0009: the interim deviations with their end conditions: no rights per file (until the port carries VRE permissions), only the current configuration format (until a second DaTEI project or a configuration we do not maintain), data refreshed by restart (until DEV-7622), images served by the VRE's Sipi (until `media` serves assets), fragments as `text/html` responses rather than server-sent events (ADR-0004), no end-to-end suite with JavaScript on and off
- [x] ADR-0009: the closing paragraph no longer describes the incubator's port by hash; the plain-git, 100 MB sentence reflects that stage data arrives through the VRE bridge
- [x] ADR-0009: `Not yet in code` lines for what Phases 2 to 6 build, each with its Linear issue
- [x] ADR-0009: its Consequences no longer say `ingest` is renamed on entry or the custom-element prefix is undecided (the incubator already uses `tei-` and `rebuild`)
- [x] ADR-0012: one sentence allowing a capability's port to list the projects that hold its configuration, with the reason a project listing does not make the port drift toward a file system
- [x] ADR-0012: the stand-in is written by the VRE bridge as well as by hand, and records its provenance either way; the Ready token and the file manifest are part of its layout, and change reaches a reader through its port, never the folder
- [x] ADR-0003: DaTEI is no longer only "planned beside them" (as a `Not yet in code` line until Phase 5), and the stand-in is not only "a committed directory"
- [x] `areas/access/CONTEXT.md`: the statements that DaTEI is "not built here yet", "a vocabulary seed" and waits to declare its port say what is decided, as `Not yet in code` where the code comes later
- [x] `areas/access/datei/CONTEXT.md`: vocabulary for stored name, logical path, file mapping, file manifest, Ready token, file source, project state (pending, ready, failed)
- [x] `areas/access/datei/CONTEXT.md`: the statements on reading versions N and N-1, rights per row, "no code here yet" and the open URL layout say what is decided
- [x] `areas/access/media/CONTEXT.md`: the stand-in on stage is written by the VRE bridge (not only "edited in place by a person and never generated", not only plain git), and the planned DaTEI adapter and `datei_ports` dependency are named
- [x] `docs/src/git-conventions.md` lists the `datei-*` crate scopes in its advisory vocabulary
- [x] Run `just check`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 1b: ADRs and CONTEXT files follow the revision (dsp-repository)

Documentation only, on `main`, the first pull request of the stack's remainder; Phases 2 to 6 stack on it. ADRs are rewritten in place, with no amendment sections; the commit body records what each said before (`docs/adr/CLAUDE.md`). What later phases build is written as `Not yet in code: … (DEV-nnnn)` lines.

### dsp-repository

- [x] ADR-0009: the port has `projects()`, the projects whose current generation holds `datei.toml`, and `project(shortcode)`, which returns a `FileSource` pinned to the generation current when it is created; `FileSource` serves `layout()` and `configuration()` apart from the edition's files, which it serves by logical path, so no file name is reserved
- [x] ADR-0009: the generation pin stands in for the provenance ADR-0012 asks both ports to serve; recorded as a deviation that ends with DEV-7938
- [x] ADR-0009: activation starts once CPE's first activation has ended, at once when CPE is not mounted, and when CPE's activation panicked
- [x] ADR-0009: `media`'s adapter maps logical paths to stored names through the generation's `file-manifest.json`; DaTEI reads `datei.toml` and `file-layout.xml` only, and neither the manifest nor stored names
- [x] ADR-0009: project names come through a port DaTEI declares, answered from DPE's project metadata by a new `dpe-store` crate (the provider's store crate ADR-0003 permits), with the shortcode as fallback
- [x] `dpe-store` is named, as not yet in code, where DPE's crates are listed (`areas/access/CONTEXT.md`) and in ADR-0009; ADR-0003 lists capabilities, not their crates, and its rule stands
- [x] ADR-0009: `datei.toml` carries the project's theme; `{base}/{shortcode}/theme.css` and `{base}/{shortcode}/logo.svg` are project routes; the logo and the static files send CPE's asset policy
- [x] ADR-0009: the Rebuild prepares navigation, with its painting in `datei-core` and its reads in `datei-store`; `datei-store` holds the one write that finishes a model
- [x] ADR-0009: two fragment endpoints in the `text/html` deviation; the deviation on end-to-end suites stays while ADR-0004 asks for journeys with JavaScript disabled, and goes if ADR-0004 no longer does; ADR-0004's own `Not yet in code` line names both endpoints
- [x] ADR-0009: the sentences of Phase 1 that put the manifest among the documents DaTEI reads by fixed name are gone; the "data refreshed by restart" deviation keeps its end, DEV-7938, and no text says restarts are routine
- [x] ADR-0009: `access-server` compresses responses for the Access Area; DaTEI's router carries no compression
- [x] ADR-0009: an Unknown project answers 404 with `no-store`, with no robots header even when hidden
- [x] ADR-0009: the closing paragraph on the configurator says Phase 3b's vendored copy is the one engine, with its `Not yet in code` line (DEV-7937)
- [x] `areas/access/datei/CONTEXT.md`: *File source* by logical path; *Stored name* and *File manifest* described as `media`'s, which DaTEI does not read; *Rebuild* in six steps; new terms *Theme*, *Chrome contract*, *Project name*
- [x] `areas/access/CONTEXT.md`: *Unknown project* covers DaTEI's meaning (a shortcode `projects()` did not list) beside CPE's
- [x] ADR-0012: the file manifest is `media`'s, which maps a reader's key to a stored name; no text names `file(shortcode, name)` for DaTEI or a restart as a refresh
- [x] `areas/deposit/docs/adr/0005-the-vre-bridge-feeds-the-access-areas-stand-ins.md`: the file mapping and logical paths are DaTEI's contract with the bridge; the file manifest is `media`'s
- [x] `areas/access/media/CONTEXT.md` (*Serve DaTEI*): `project(shortcode)` pins the generation; the adapter reads the generation's `file-manifest.json` and refuses a layout entry the manifest does not hold, an `iiif` entry, a duplicate key, a stored name shared by keys of different IRIs (two keys of one IRI share the bridge's one download), and an unknown format or version
- [x] Run `just check`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: DaTEI's ports, core, store and store-build crates under Bazel (dsp-repository)

**Gate: H3** — resolve before starting this phase.

The crates that need no web framework, with the Rebuild's test against a fake port (ADR-0008). Copied from dsp-incubator `main` at Phase 0b's merge commit (the Phase 2 pin), pinned by SHA in the commit body, then split. It stacks on Phase 1b.

### dsp-repository

- [x] `MODULE.bazel`: `crate.spec` for `lightningcss` (`1.0.0-alpha.71`), `cel` (`=0.14.3`, with the exact-pin reason) and `parcel_selectors` (`0.28.2`); the existing `unicode-normalization` spec is reused; rusqlite's features extended by `hooks` and `cache`; quick-xml raised to `0.41` with `serialize`; any further crate the engine names; `just repin`
- [x] quick-xml 0.41: `dpe-api-oai`, which writes XML with it, builds and passes its tests; the ignores of RUSTSEC-2026-0194 and RUSTSEC-2026-0195 in `justfile` and `osv-scanner.toml` stay, with their reason rewritten: oxigraph (`oxrdfxml`, `sparesults`) still pulls quick-xml 0.37.5 (provisional, the owner's answer at the final review)
- [x] Copied files are registered with `git add -N areas/access/datei` before `just fmt` and `just check`, which only see tracked files (as does `check-datastar-attributes.sh`); the new gate script lists files the same way
- [x] The new crates build for the musl platform before any DaTEI code is copied: `bazel build --platforms=//platforms:linux_x86_64_musl $(bazel query 'kind(alias, @crates//:*)')` (`docs/learnings/build-errors/crates-hub-aliases-are-manual-wildcard-builds-nothing.md`); if it fails, stop and report
- [x] Placement table, before any code is copied: generated from the engine's and presenter's real `use` dependencies at the pin, assigning every module (or, for mixed modules, every function) to a crate under these rules, and committed in the commit body:
  `datei-ports` std only; `datei-core` no database crate, no Maud, no web framework, no `std::fs`; `datei-store` reads, plus the write that finishes a model; `datei-store-build` writes; `datei-web` views (Maud), no database crate; `datei-server` routes, the presenter's SQL until DEV-7939, filesystem work. The table resolves each case below and any further one it finds; a module that fits no crate is split, not exempted. Code only the configurator calls (`viewer/link_report.rs`, the configurator's write paths) is left out and named in the table, for Phase 3b
- [x] Known case: `IrError` wraps `rusqlite::Error` and carries a pool failure as `Pool(String)` (`ir/error.rs`) yet is used by core modules (`core/error.rs`, `ir/types.rs`, `ir/search_profile.rs`, `processing/css_root_url.rs`); split into a core error without `rusqlite` and a store error that wraps it, placing `NavigationOutOfDate` (with `nav_prepared::Cause`) and `NavigationNotPrepared` by the rule; the store error repeats each core variant under its own name (`From` maps by name) rather than wrapping it
- [x] Known case: `config/display_unit.rs` calls `ir::view_spec`, which runs SQL; split `view_spec` into types (core) and materialisation (store)
- [x] Known case: `ir/search_strings` is mostly SQL (`mod.rs`, `walk.rs`, `windows.rs`); only its pure parts go to core
- [x] Known case: the mixed read/write modules (`ir/db.rs`, `view_config`, `page_setup`, `view_files`, `view_edited_styles`, `driven_grid`, `ir/lifecycle.rs`, `ir/nav_prepared.rs`, `ir/header.rs`) are split by function, the theme's `get_theme_toml_in_conn` / `set_theme_toml_in_conn` among them; `IrDb`'s connection and transaction accessors stay public for `datei-store-build` and `datei-server` (Rust has no friend crates; `datei-web` is kept from them by its BUILD dependencies)
- [x] Known case: the viewer's `impl IrDb` blocks (`viewer/carried_query.rs`, `column_control.rs`, `render.rs`, `render_chunk.rs`) move into `datei-store` as free functions, or are left out where only the configurator calls them
- [x] Known case: the pipeline calls `viewer::slot_render::rebuild_slot_relocation_membership_in_conn` (writes; to `datei-store-build`), which calls `apply_ref_filters` and `resolve_slot_root` (SQL reads the renderer also uses; to `datei-store`)
- [x] Known case (R4): the Rebuild's navigation step (`viewer::nav_prepare::prepare`) calls `dt_printer::prepare_table`, which reads while it paints (`file_name_of`), and builds `EntityLinkCtx` from the connection; all three it uses (`prepare_table`, `nav_prepared::store_table`, `EntityLinkCtx::build`) are `pub(crate)` today. Split both: the reads (a table's definition, its rows' nodes, file names, the entity-link context, the route map) into `datei-store` functions returning plain structs, the painting into `datei-core` pure functions over them; `datei-store-build`'s navigation step calls reads, painting and `nav_prepared::store_table`, and the renderer's own use of `prepare_table` goes through the same split
- [x] Known case: `chrome_contract.rs`, `chrome_theme.rs`, `output/svg_sanitise.rs` and the modules they import (`ir/fingerprint_encoder.rs`, `output/bundled_fonts.rs`) read neither SQL nor files and go to `datei-core`, with the contract's insta snapshots and the theme fixture corpus (`tests/fixtures/themes/`)
- [x] The Rebuild stores `[project.theme]` as written (`apply_config`, `set_theme_toml_in_conn`); test: a `datei.toml` with a theme rebuilds into a model whose stored theme reads back equal
- [x] Known case: the engine's `shortcode` module is replaced by `datei_ports::Shortcode`, so there is one shortcode type
- [x] `areas/access/datei/ports`: `datei_ports` with the trait `DateiFiles` (`projects()`, `project(shortcode)`), the per-project trait `FileSource` (`layout()`, `configuration()`, `file(&LogicalPath)`), the project-name port, `Shortcode`, `LogicalPath` and `PortError` (std only, replacing the incubator's `thiserror` enum)
- [x] `datei_ports`: a `testonly`, std-only fake keyed by logical path, implementing every trait, able to inject `NotFound`, `Unavailable` and a panic, and to replace a project's files after a `FileSource` was created
- [x] `datei_ports`: a contract check (as CPE's) that every adapter must pass: `projects()`, `project()` for a known and an unknown shortcode, `layout()`, `configuration()`, `file()`, `NotFound` versus `Unavailable`, and a `FileSource` that keeps serving the files it was created with after the project's files are replaced
- [x] `areas/access/datei/core`: `datei_core` with the modules the table assigns, including `files::{LogicalPath, FileLayout, FileRole}`, `ProjectFiles` and `ProjectFilesError` (with `NotUtf8`), reading through `datei_ports::FileSource`
- [x] `datei_core`: a `testonly` builder that writes a project (layout, files) into the ports fake, replacing `MemoryFiles::insert`
- [x] `areas/access/datei/store`: `datei_store` with `IrDb` (open, pragmas, schema, read accessors, the method that finishes a model), the read-only pool and the read modules the table assigns (the handle type for `datei-web` moved to Phase 3, which builds `datei-web`)
- [x] `areas/access/datei/store-build`: `datei_store_build` with the write functions over `IrDb`, the Rebuild (six steps), pipeline, loaders, config document, search and fields index builders, navigation preparation and chunk label persistence
- [x] `ReadModel` in `datei-store`: opens the read-only pool, checks out under a timeout, runs reads inside `interact` and maps an `interact` panic to an error
- [x] `eng.yaml`: security reviewer on `areas/access/datei/store/**` and the `datei-core` files holding `chrome_theme` and `svg_sanitise` (the `areas/access/datei/server/**` entry moved to Phase 3)
- [x] `check-capability-deps.sh` bans database crates in the `web` role (test targets included), with a case in `check-capability-deps.test.sh`, for every capability if the existing crates pass, otherwise for DaTEI's; `store-build` is named as a role with `store`'s rules plus its writes
- [x] A gate script, run by `just check`, refuses `std::fs`, `Path` filesystem calls and `Command` in `datei-ports`, `datei-core` and `datei-store-build`, and `Connection::open(` outside `IrDb` and its read pool; test code (a crate's `tests/` and `testing/`, `tests.rs`, `*_tests.rs`, `#[cfg(test)]` modules) is exempt from both rules, since the moved tests keep models in temporary directories and open raw connections to inspect them (provisional, the owner's answer at the final review); its test rejects a fixture with each forbidden call and accepts one with `open_in_memory` in a test
- [x] The commit body lists every crate the move adds to `MODULE.bazel`; any that is not a small, established crate is raised in the pull request for an explicit OK, as `lightningcss` and `cel` were (`parcel_selectors` among them); `jsonschema` and `ureq` enter `testonly` targets only (`ureq` through the reproduction helper, Phase 3)
- [x] `include_str!`/`include_bytes!` resources (fonts with Jost, CSS, schema, the content-model table) are in `compile_data`, found with `git grep -nE 'include_(str|bytes)!|CARGO_MANIFEST_DIR'` over the copied crates
- [x] The copied code passes the repository's clippy without blanket `#[allow]`s; production `unwrap()`/`expect()` the lints refuse are fixed and listed in the commit body with what each now does; any remaining allow is listed there too
- [x] `check-adr-refs` passes: incubator ADR numbers are qualified or removed
- [x] The engine's tests move with their crates, with `testonly` test-support variants where several crates need them; each crate's integration tests stay one test binary (`tests/main.rs`, as the incubator builds them), one `rust_test` with its insta snapshot directory in `data`; snapshots renamed by the move are accepted with `cargo insta`, never by renaming files (`docs/learnings/test-setup/insta-snapshot-accept-by-rename-keeps-assertion-line.md`)
- [x] Tests that read the incubator's `testcorpora` (edition inputs ADR-0009 keeps out of `areas/access/datei/`) are not moved; the commit body lists them, and Phase 3b runs them against the moved crates
- [x] Test count: a script in the commit body counts tests per source file (`#[test]`, `rstest` cases, insta files) in the incubator at the pin and in the moved crates; the commit body records both numbers and lists every test not moved in this phase
- [x] Test (ADR-0008): `datei-store-build` rebuilds the reproduction fixture from empty against the fake port twice; a dump of every table, excluding named volatile columns, is equal
- [x] Check (R9): Keller (083C, from H10) and the Bibles (086A) are built by the incubator's `da-tei rebuild` at the pin and by `datei-store-build` from the same files and `datei.toml`; every table is compared by row count and content hash, named build-time columns left out; the commit body records the result, and each difference with its cause; a difference whose cause is not found stops the phase and is reported
- [x] Run `just check`; it passes
- [x] Run `just test`; it passes
- [x] Remove the ADR-0009 and ADR-0003 `Not yet in code` lines this phase closes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: DaTEI's web and server crates, moved, with hidden projects honoured (dsp-repository)

A move: the presenter as a library, serving at a base, with its incubator activation (blocking, then serve) kept. Phase 4 changes activation. The new behaviour is the hidden-project obligations, which `areas/access/CONTEXT.md` already requires of DaTEI, the Unknown project's 404, and project names through the port. Phase 3 introduces `Project` (the model, published views, search, index pages, finders, the name and the validated theme) and the loader that builds it from a model; Phase 4 calls that loader after each build.

### dsp-repository

- [x] Golden crawl: at the Phase 2 pin, a recorded command serves the reproduction fixture, with a theme that sets tokens, a bundled font and a logo, with the incubator presenter at base `/datei`, sending `Accept-Encoding: identity`, and writes every route's status, headers (`content-type`, `datastar-*`, `cache-control`, `etag`, `location`, `x-content-type-options`, `content-security-policy`) and body to a committed fixture; fragment URLs are taken from the pages' `@get` attributes and requested with `Datastar-Request: true`; the command is in the commit body (`dsp-incubator/cpe/docs/learnings/best-practices/proving-a-move-only-refactor-byte-identical-takes-more-than-snapshots.md`)
- [x] `eng.yaml`: security reviewer on `areas/access/datei/server/**` (moved from Phase 2: `eng_yaml.py validate` refuses a glob that matches no tracked file)
- [x] `areas/access/datei/web`: `datei_web` with the viewer and the presenter's page rendering, Maud only, no axum or tower
- [x] The presenter's own SQL (`search_service.rs` with its query deadline, `serve.rs`, `serve/finder.rs` and `serve/finder/` with `chips.rs`, `serve/index.rs`, `serve/unit_list.rs`, `serve/theme.rs`) stays in `datei-server`, calling `datei-store`'s `IrDb` accessors where it used `IrDb::*_in_conn`
- [x] Phase 3's server reads prebuilt models from `DATEI_READ_MODEL_DIR/<shortcode>.sqlite`, the layout Phase 4 builds into; its tests build the models with `datei-store-build` into a temporary directory
- [x] `datei-store`: the handle type for `datei-web`, over which the viewer's reads run (moved from Phase 2: its shape follows the renderer this phase moves)
- [x] The 15 viewer files that take `&Connection` (`viewer/{back_links,carried_query,column_control,destinations,driven_printer,dt_printer,entity_links,milestone_stamp,mod,reference_links,relation_facts,render,render_chunk,slot_render}.rs`, and `link_report.rs`, which only the configurator calls) call `datei-store` functions over its handle type; their raw SQL moves into `datei-store`
- [x] `areas/access/datei/server`: `datei_server` with routes, configuration (`DATEI_BASE`, `DATEI_READ_MODEL_DIR`, the hidden set), search, index pages, finders, the unit list, the theme (`serve/theme.rs`), the header links and the facade `Datei`
- [x] The routes `<base>/`, `<base>/style.css`, `<base>/datastar.js` and `<base>/fonts/{file}` are gone; `landing_view` is deleted
- [x] `<base>/_static/{*path}` serves `style.css` (the chrome stylesheet, `serve/chrome.css`), `datastar.js` and `fonts/{file}` from a fixed table, with a completeness test over the resources (every bundled font, Jost's included), `X-Content-Type-Options: nosniff` and the asset policy; fonts keep their immutable cache policy, the other two do not
- [x] The project routes `<base>/{shortcode}/theme.css` and `<base>/{shortcode}/logo.svg` move with the presenter: `theme.css` linked with its digest as `?v=`, `immutable` for the current digest and `no-cache` for another, a weak ETag answering a matching `If-None-Match` (lists, `W/`, `*`) with 304 carrying `ETag` and `Cache-Control`; `logo.svg` with `nosniff` and the asset policy
- [x] The prefix the presenter passes to `bundled_fonts::asset` and `stylesheet_href` (`serve.rs`, `serve/theme.rs`), the font stylesheets a view's and a theme's `fonts` load, the page shell's stylesheet and script links and the reproduction list point at `<base>/_static`
- [x] Project names: the presenter's `--labels` file and its `std::fs` read are not moved; the page shell and every heading that names the project take the name from the project-name port, falling back to the shortcode, with the port's fake in tests
- [x] The presenter's `CompressionLayer` is not moved; `access-server` compresses (Phase 5)
- [x] ADR-0007's seam rule 1 (no other CPE target grants a package outside the capability) is reworded to allow the shared vendored client; the commit body records the rule's old text
- [x] The Datastar client is CPE's vendored file, shared through a filegroup in `areas/access/cpe/BUILD.bazel` (no new package under `cpe/public`, which would empty CPE's `public` glob) with visibility to `datei/server`; a test pins its SHA-256 (as the incubator's `tei_serve_boot.rs` does); `cpe/public/vendor/README.md` and `ARCH-MAP.md` record the shared file
- [x] `datastar.rs`'s five actions are built with `shared_datastar`: `get` and `unit_list` (with `Get::plus_js`) from what exists; `shared_datastar` gains builders for `option_switch` and `scoped_submit`, and for `submit_with_focus` only if a stable `id` does not keep focus through the morph (checked against the vendored client first); each with tests; its encoded path encodes `\n` and `\r` (`%0A`, `%0D`), with a test of a URL holding a newline that stays inside its string literal
- [x] `shared/datastar/BUILD.bazel` grants `datei/web` and `datei/server`
- [x] `@match` scrutinees in `html!` are bound with `@let`, and `html!` call arguments move into a `let` or helper, before `just fmt`
- [x] Hidden projects: a layer on DaTEI's router adds `X-Robots-Tag: noindex, nofollow` to every response under a hidden project's prefix, comparing against upper-case shortcodes, as `cpe-server`'s `robots_for_hidden_projects`
- [x] Unknown projects: a shortcode without a model answers 404 with `Cache-Control: no-store` and no robots header, as `cpe-server` answers one
- [x] DaTEI's router registers its routes without the base and ends in a fallback answering DaTEI's 404; the hidden-project and 503 layers wrap the fallback as well
- [x] Hidden projects: the page shell renders `<meta name="robots" content="noindex, nofollow">` for a hidden project
- [x] `tei-serve` and `presenter.toml` remnants are not moved; the rule of `tei_serve_type_safety.rs` becomes a text test on `datei-server`: request handlers name only `ReadModel`, and `IrDb::open` appears only in the activation module
- [x] A text test, as `no_pub_item_names_another_cpe_crate`, fails when a `pub` item of `datei-server` names another DaTEI crate
- [x] The reproduction comparison (`serve/reproduction.rs`, `tei-compare`) moves as a `testonly` helper of `datei-server`
- [x] The presenter's tests move (`tei_serve_boot.rs`, `presenter_base.rs`, `presenter_urls_from_project_root.rs` among them, including the `data-ignore` container checks in `page_width.rs` and `presenter_finder.rs`), as one test binary; the commit body lists moved, rewritten and dropped tests with counts
- [x] Test: `datei-server` serving the fixture at `/datei` matches the golden crawl, except for the changes listed in the test: the removed routes, `_static` paths, `nosniff` and the asset policy, Datastar action markup, the robots header and meta tag for a hidden fixture project, the project name from the port, and no `content-encoding`
- [x] Test: a hidden project's pages, fragments, `theme.css`, `logo.svg` and 404s carry `X-Robots-Tag`, and its pages the meta tag; a project not hidden carries neither; an Unknown project's 404 carries neither and `no-store`
- [x] Test: a project whose theme has a break serves the theme's valid part; one whose theme names a font family outside the bundled catalog loads none for it and reports it; one without a theme links no `theme.css` and answers 404 for it
- [x] Test: deposited `<script>`, `on*` attributes and `javascript:` in `@target` and `@ref` render inert
- [x] Test: path traversal (`..%2f`, encoded and doubled) under `<base>/_static/` (including `fonts/`) and `<base>/<shortcode>/…` is refused, and a deep `_static` path never reaches a project route
- [x] Check (R9): `tei-compare` of Keller (from H10) and the Bibles, the incubator presenter at the pin against `datei-server` at `/datei` over the Phase 2 models, with the listed changes allowed; run outside CI (it takes over an hour for Keller); its result recorded in the pull request, each difference with its cause; a difference whose cause is not found stops the phase and is reported
- [x] Remove the ADR-0009 `Not yet in code` lines this phase closes
- [x] Run `just check`; it passes
- [x] Run `just test`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3b: the configurator builds against the vendored DaTEI crates (dsp-incubator)

One pull request in dsp-incubator. From its merge on, DaTEI's engine has one copy: fixes land in dsp-repository and reach the incubator by moving the pin.

### dsp-incubator

- [x] The incubator owns the Cargo manifests of vendored crates (DEV-7937): `cpe/tools/vendor.sh` no longer copies or deletes them and `vendor-diff` ignores them, while it still fails on any other difference `vendor/PATCHED` does not list; the manifests follow `MODULE.bazel` and the BUILD files; `cpe/vendor/README.md` says how to update them after a pin move; CPE's copy is refreshed to a current pin and its build and tests pass
- [x] `cpe/docs/adr/0013-new-projects-are-prototyped-against-a-vendored-monorepo-cpe.md` says the manifests live in the incubator again (the monorepo has none since it builds with Bazel), and that DaTEI is vendored with the same tool
- [ ] The DaTEI crates (`datei-ports`, `datei-core`, `datei-store`, `datei-store-build`, `datei-web`, `datei-server`) and the shared crates they name (`shared/datastar` and the vendored Datastar client among them) are vendored at the Phase 3 merge commit, through the same tool, with any data directories they read in `vendor/DATA`
- [x] `fmt` and `lint` cover the incubator's own crates only, never the vendored ones (`dsp-incubator/cpe/docs/learnings/build-errors/bare-cargo-commands-at-a-virtual-workspace-root-cover-every-member.md`)
- [x] `da-tei/crates/datei-engine` and `datei-presenter` are deleted; the configurator (`da-tei`) and `datei-test-support` build against the vendored crates
- [x] What the configurator needs that Phase 2 left out (`link_report`, the configurator's write paths, the `impl IrDb` blocks only it calls) goes into an incubator-owned crate on top of the vendored ones; nothing that loads or renders lives there
- [x] The testcorpora-backed tests (the engine's and `bibles_demo_config_applies`) run against the vendored crates
- [x] `just da-tei ci` passes; `da-tei theme-check`, `rebuild` and `publish` work as before, and `theme-check` checks against the vendored chrome contract, the one the server runs
- [x] Check: a configuration and theme the configurator accepts give, with the vendored crates, the same Keller and Bibles read models as `datei-store-build` gives in dsp-repository
- [x] `da-tei/CLAUDE.md` and the architecture docs describe the vendored crates and where engine changes are made
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: activation in the background, one project at a time, read models on disk (dsp-repository)

### dsp-repository

- [x] `Datei::new(&DateiConfig)` does no I/O and cannot fail
- [x] `Datei::activate(Arc<dyn DateiFiles>, Arc<dyn ProjectNames>, shutdown: Arc<AtomicBool>)` runs blocking, once per process (a second call is refused and logged), inside an outer `catch_unwind`
- [x] `activate`'s first step creates `DATEI_READ_MODEL_DIR` if missing and checks it by writing and removing a probe file; a refused or unwritable directory is logged and every DaTEI route answers 503
- [x] Discovery: `projects()` `Ok` sets the project list, once per activation (it is not re-read); `Unavailable` is logged at error and every DaTEI route keeps answering 503
- [x] Start-up cleanup deletes every top-level file matching DaTEI's exact name pattern, regular files only, without following symlinks or recursing
- [x] Per project, in order: take the project's `FileSource` with `project(shortcode)`, once (`UnknownProject` fails the project); read `datei.toml` through its `configuration()` and parse it as a `ConfigDoc`; refuse a file that is not UTF-8, does not parse or is not the current format; refuse a `meta.shortcode` that differs from the project's shortcode (a missing one is accepted, as the configurator leaves it optional)
- [x] `datei-store`: an `IrDb` method finishes a model: checkpoint `(TRUNCATE)` asserting `(0, 0)`, `journal_mode=DELETE`, close; with a test
- [x] `datei-store-build`: the Rebuild takes a cancellation check, called between its six steps and between files within a step
- [x] `datei-store-build`: a test seam lets a test inject a write failure into a build
- [x] Per project: open `ProjectFiles` over that `FileSource`, and build into `<shortcode>.building.sqlite` with `datei-server`'s port of `rebuild_in_place`, finishing with checkpoint `(0, 0)`, `journal_mode=DELETE`, close, sidecar check, `fsync`, rename, directory `fsync`
- [x] Each project's build runs inside `catch_unwind`; on failure or panic the writer is dropped, the build files are deleted, the marker is removed, and then the project is marked failed
- [x] `<shortcode>.rebuilding` is written before each build through a temporary file and a rename, holding an attempt count and a start time
- [x] At start, a project whose marker shows two interrupted builds is marked failed and skipped, logging its name, the start time and how to clear it; with one, the count is raised and the build runs
- [x] On shutdown, `activate` stops at the next cancellation check (between projects, between Rebuild steps, between files within a step), deletes the current build's files and its marker, and returns
- [x] After a build, Phase 3's loader builds the project's `Project` from the model and the name port alone (no file is read after the build): published views, search, index pages, finders, its name (read once, else the shortcode) and its theme; it is swapped in; the theme is validated and each report is logged with `project_id`, a break at warn; a failure loading them fails only that project, a theme report never does
- [x] Project state: `Discovery::NotRun` or `Discovery::Ran(HashMap<Shortcode, ProjectState>)` under one `RwLock`, poison-tolerant, never locked across a build or `.await`
- [x] Phase 3's gate middleware answers 503 with `Retry-After: 30` and `Cache-Control: no-store` for every DaTEI route before discovery and for a pending or failed project, on a copy of CPE's self-contained 503 page (`cpe-server`'s is crate-private); a shortcode not listed is an Unknown project and answers 404 with `no-store`
- [x] The read-only pool opens with `mode=ro`, `immutable=1`, `query_only`, the memory map, a pool size and a checkout timeout; a missing model file is an error, never a new database
- [x] Every read-model read runs inside the pool's `interact`; an `interact` panic is a logged 500
- [x] Each project's build logs its start, its Rebuild steps and its end with `project_id` and `elapsed_ms`; a failed project logs an error naming it
- [x] Test: a project whose build panics fails alone, leaving no marker and no build files, while another project serves
- [x] Test: while one project builds, an already ready project serves
- [x] Test: after a background build, the project's search, an index page, its unit list and its `theme.css` answer, and its pages show the name the port gives
- [x] Test: a build reads every file from the generation its `FileSource` was created with, when the fake's files are replaced mid-build
- [x] Test: before discovery, every DaTEI route answers 503 with `Retry-After` and `no-store`; an unlisted shortcode then answers 404 with `no-store`
- [x] Test: after a successful build the directory holds exactly `<shortcode>.sqlite` for the project, and serving it creates no sidecar
- [x] Test: a model file missing when the pool opens makes its project answer 503, not an empty page
- [x] Test: planted model files, building files and sidecars are removed at start; a file outside the pattern and a subdirectory whose name matches the pattern are kept
- [x] Test: one surviving marker leads to a build; two interrupted builds mark the project failed without building it
- [x] Test: cancelling mid-build leaves no marker and no build files, and the next activation builds the project
- [x] Test: an injected write failure leaves no files and no marker, and a failed project
- [x] Test: a hidden project that is pending, and one that has failed, each answer 503 with `X-Robots-Tag`; a hidden ready project answers its pages with it
- [x] Test: a missing `DATEI_READ_MODEL_DIR` is created; one that cannot be created (a path under a regular file, which fails for root too) makes every DaTEI route answer 503
- [x] Test: `projects()` `Unavailable` keeps every route at 503
- [x] Test: a second call to `activate` is refused and logged
- [x] Test: a panic inside `interact` answers a logged 500
- [x] Test (table): a `datei.toml` that is `NotFound`, not UTF-8, unparseable, of an older format, or for another shortcode, and a `project()` answering `UnknownProject`, each fail the project alone
- [x] Test: a listed project whose `file-layout.xml` is `NotFound` fails alone
- [x] Test: a project built from a fake `FileSource` whose `datei.toml` holds a theme with a logo and a bundled font serves that `theme.css`, `logo.svg` and font; one whose theme has a break builds, serves the theme's valid part and logs the report with its `project_id`
- [x] Remove the ADR-0009 `Not yet in code` lines this phase closes
- [x] Run `just check`; it passes
- [x] Run `just test`; it passes
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 5: `media` serves DaTEI's port; `access-server` compresses and mounts DaTEI at `/datei` (dsp-repository)

### dsp-repository

- [x] `media-store` implements DaTEI's port beside `LiveDepositedFiles`, as `media/CONTEXT.md` (*Serve DaTEI*) describes: `projects()` lists the projects `known_projects` returns whose token's generation holds `datei.toml`; a missing `MEDIA_DATA_DIR` lists none
- [x] `media-store`'s `project(shortcode)` resolves the generation once (`read_token`, `generation_dir`) and returns a `FileSource` that reads only below it; an unknown shortcode or a missing token is `UnknownProject`
- [x] `media-store`'s `FileSource` reads the generation's `file-manifest.json` once, maps each logical path to its stored name, and reads `<dir>/<shortcode>/<generation>/<stored name>` with CPE's strict name check and symlink refusal; `configuration()` and `layout()` read the generation's `datei.toml` and `file-layout.xml`; a stored name equal to either is an edition file like any other; a missing file is `NotFound`, other I/O `Unavailable`
- [x] `media-store`'s `FileSource` refuses, naming the logical path or key: a layout entry the manifest does not hold, an `iiif` entry where a file is expected, two entries with the same key, a stored name shared by keys of different IRIs (two keys of one IRI share the bridge's one download), a manifest of another format or version, and a manifest that does not parse
- [x] `areas/access/dpe/store`: a new crate `dpe_store` (role `store`, depending on `dpe-core` and `datei-ports`) implements `ProjectNames` over DPE's project metadata (`dpe-core`'s `ProjectRepository`, `get_by_shortcode`), with `datei_ports` granted to it; it passes `datei_ports`' name contract (a known shortcode's name, `None` for another)
- [x] `ARCH-MAP.md` records `dpe-store`
- [x] `media/store/BUILD.bazel` names `datei_ports`; `media_store_for_tests` grants `//areas/access/datei/server`; the adapter's tests write their fixtures into a temporary directory as real files (the stand-in's readers refuse symlinks), so none is committed
- [x] `vre-bridge-core`'s `datei.rs` module comment says the file mapping is DaTEI's contract with the bridge and the manifest is `media`'s
- [x] Test (`media-store`): the adapter passes `datei_ports`' contract check, the generation pin included (a token replaced after `project()` leaves the source on its generation)
- [x] Test (`media-store`): the manifest cases: flat stored names mapped to keys with a space, an umlaut and two files of the same base name in different folders; a missing layout entry, duplicate keys, a stored name shared across IRIs, an `iiif` entry, an unknown format or version and an unparseable manifest each refused
- [x] Test (`media-store`): `projects()` lists a project whose current generation holds `datei.toml` and leaves out one without a token, one whose generation lacks `datei.toml` and a non-shortcode name; a missing `MEDIA_DATA_DIR` lists none
- [x] `media/CONTEXT.md` says `media` serves DaTEI, maps its manifest and lists its projects
- [x] `ARCH-MAP.md` (`areas/access/media`) says `media` serves DaTEI, maps its manifest and lists its projects
- [x] `access-server` adds tower-http's `CompressionLayer` (gzip and brotli) for DPE, CPE and DaTEI in `assemble()`, declared before the OTel layers and with `/healthz` and `/telemetry/collect` declared after it, so both are left out; fonts are left out by a predicate on `font/*` content types; test: a DPE, a CPE and a DaTEI page answer compressed to a client that accepts it, and uncompressed to one that does not
- [x] `access-server` constructs DaTEI's adapter over `MEDIA_DATA_DIR` and the project-name port, hands DaTEI the hidden set, and calls `Datei::activate` in `spawn_blocking` after the bind, once CPE's first activation has ended (`Cpe::follow` returns after it; DaTEI waits on the `JoinHandle` `activate_in_background` returns, which `serve()` discards today, and a `JoinError` from a panic releases it too), at once when CPE is not mounted; `/healthz` does not wait for it
- [x] `access-server`'s shutdown path sets DaTEI's cancellation flag before the graceful shutdown completes (the existing `shutdown_signal()` future is consumed by `with_graceful_shutdown`, so the flag is set from it)
- [x] Test: DaTEI activates when CPE is not mounted, when CPE's first activation has ended, and when CPE's activation panics
- [x] Test: a shutdown during a DaTEI build lets `access-server` exit and leaves no marker
- [x] `access-server` nests DaTEI's router at `DATEI_BASE` (generalising `mount_cpe`, including its explicit `{base}/` route handling), inside the baseline headers layer, so DaTEI's responses carry `nosniff` and the baseline policy unless they set their own
- [x] `app()` and `assemble()` build CPE's and DaTEI's mounts separately, each inside its own `catch_unwind` on a clone of the router before it; a panicking DaTEI mount leaves DPE and CPE serving, with an error naming `DATEI_BASE`, and the other way round
- [x] An empty `DATEI_BASE` leaves DaTEI unmounted; a base equal to or under `/dpe`, `/healthz`, `/telemetry`, `/ark:` or CPE's base is refused and logged
- [x] Test: a `DATEI_BASE` that is empty, or equal to or under `/dpe`, `/healthz`, `/telemetry`, `/ark:` or CPE's base, leaves DaTEI unmounted with a log line
- [x] Test: span names for DaTEI's routes are the route template (`GET /datei/{project}/{view}`); unmatched paths get the bare method, never a raw path
- [x] The test that fails on a `"/cpe` literal in `access-server`'s `src/` (`no_source_outside_the_tests_writes_cpes_base`) also covers `"/datei`
- [x] Test (`serve.rs`): with DaTEI mounted and its activation held, DPE and CPE answer as without DaTEI, and DaTEI's routes answer 503
- [x] Test: a path under `/datei` that matches no project route answers DaTEI's 404, not DPE's
- [x] Test (`serve.rs`): a hidden DaTEI project carries `X-Robots-Tag` through `access-server`, as the hidden CPE project does, on its page (with the robots meta tag), on `/datei/<shortcode>/`, on its `theme.css` and on an unmatched path under its prefix (`/datei/<shortcode>/a/b/c/d`), each answered by DaTEI
- [x] Test (`serve.rs`): a themed project's `/datei/<sc>/theme.css` answers with its `immutable` policy and ETag (and 304 to a matching `If-None-Match`); `/datei/<sc>/logo.svg` keeps its own CSP under the baseline layer, equal to the one CPE sends on an SVG asset (compared through both responses); a bundled face under `/datei/_static/fonts/` (file names carry a digest, `jost-regular.<sha8>.woff2`, found through the family stylesheet the page links) answers with the fonts' policy; a DaTEI page carries the baseline headers
- [x] `ARCH-MAP.md`: `areas/access/datei` loses `status: planned` and records its crates, kit, boundary rules and fingerprint (`/dune:dune-map`); `areas/access/server` records the new dependency
- [x] Measure: the incubator's Bibles at the Phase 2 pin, with its configuration exported by `da-tei backup` as `datei.toml`, laid out in a scratch `MEDIA_DATA_DIR` as the bridge writes it (`086A/.ready` naming a generation that holds the files under flat stored names, `file-manifest.json`, `file-layout.xml` and `datei.toml`), served by the recipe below; a release build's rebuild time, peak memory, peak WAL size, and the longest stretch between two cancellation checks (the finishing checkpoint, `fsync`s and rename included) are recorded, with the incubator's Keller baseline beside them
- [x] `docs/src/datei/operations.md` (new, in `SUMMARY.md`): start-up, per-project 503, the two directories, the marker and how to clear it, what an operator reads in the logs (theme reports among them), how a project gets DaTEI pages (its inputs ship with `deposit-server`, the bridge refreshes, then a restart), and how to hide it
- [x] `docs/src/datei/operations.md` records the measured rebuild time, memory and WAL (from the Measure item)
- [x] `docs/src/repo_structure.md` lists the crates
- [x] A `just` recipe writes the reproduction fixture, with a theme, in the bridge's layout (a `.ready` token in `shared-stand-in`'s format, a generation with flat stored names, `file-manifest.json`, `file-layout.xml` and `datei.toml`) into a scratch `MEDIA_DATA_DIR`, and runs `access-server` against it with `DATEI_BASE=/datei` and a scratch `DATEI_READ_MODEL_DIR`
- [x] Test (`serve.rs`): a project in the bridge's layout, with flat stored names and a manifest, renders through `access-server` the same unit page as the same project under its logical paths
- [x] `areas/access/CONTEXT.md`: DaTEI is in code; its remaining `Not yet in code` statements are removed
- [x] Remove the ADR-0009 and ADR-0003 `Not yet in code` lines this phase closes, and update ADR-0009's `Enforced by` line
- [x] Run `just check`; it passes
- [x] Run `just test`; it passes
- [x] Run `eng:test-browser` on `/datei/<shortcode>` of the fixture served by that recipe (with JavaScript on, and off as well while ADR-0004 asks for it); no defect reported
- [x] Check (R9): Keller (from H10), laid out in the bridge's layout and served by that recipe, checked with `eng:test-browser`: search and its popover, the unit filter, the finder, toggles, reference links and back-links, the header's view links, every Datastar control reacting (a key written with `-` stays inert), and the theme (logo, tokens, a bundled font); the result is recorded in the pull request
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 6: image, CI and deployment wiring (dsp-repository, ops-deploy)

**Gate: H2** — resolve before starting this phase.

**Gate: H9** — resolve before starting this phase.

### dsp-repository

- [ ] `areas/access/server/BUILD.bazel` image `env`: `DATEI_BASE=/datei` and `DATEI_READ_MODEL_DIR=/tmp/datei`, a path the nonroot user can write, so the image and Cloud Run previews run without an override; the image ships no DaTEI data and no read model
- [ ] `docs/src/dpe/operations.md` environment table lists both variables
- [ ] Workflow path filters include `areas/access/datei/**`: `a11y-dpe.yml` (push and pull request), `cloud-run-dpe-pull-request.yml`, `scout-dpe.yml`
- [ ] `docs/src/deployment.md` says so, and that previews hold no DaTEI project (their `/tmp` is memory)
- [ ] Diff dsp-incubator `main` against the vendored pin over the configurator's own crates; each engine change made there since Phase 3b is a mistake (engine changes land here), and is moved here or reverted there
- [ ] Remove the remaining ADR-0009 `Not yet in code` lines this phase closes
- [ ] `just image-smoke` also polls `/datei/0000` until its 503 turns into 404, proving DaTEI's discovery ran (no projects in the image)
- [ ] Run `just image-smoke`; it passes
- [ ] Run `just check`; it passes
- [ ] Run `just test`; it passes

### ops-deploy

- [ ] `repository.yml`: on stage, `DATEI_READ_MODEL_DIR` points below the read-write read-model mount at `/var/lib/access/db` (`ACCESS_DB_HOST_DIR`); on prod, the same once H2 gives prod a mount
- [ ] `repository.yml`: `deploy_memory`, one value for every host today, raised from `1G` to the size H2 confirms (at least `3G`)
- [ ] Check: `repository.yml`'s `ACCESS_HIDDEN_PROJECTS` default holds `083C` (`0803,083C,086A`); no change
- [ ] `repository.yml`: a stop grace period above Phase 5's longest uninterruptible stretch, scaled to Keller's size with a margin, if Docker's 10 s default does not cover it; the `deploy` role's compose template (a Swarm stack) gains `stop_grace_period` if it lacks it
- [ ] Run `just lint`; it passes
- [ ] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Human Actions

| Id | Action | Who | When | Why not the agent |
|----|--------|-----|------|-------------------|
| H1 | Done: the bridge accepted the contract and built it (`vre-bridge`, `shared-stand-in`); the formats of the file mapping and `file-manifest.json` are as *Proposed Solution* writes them, the Ready token is `.ready`, and `datei.toml`, `file-layout.xml` and the mapping are shipped inputs | Balduin | — | — |
| H2 | Get from Samuel, for prod: a read-write read-model mount like stage's `/var/lib/access/db` (sized from Keller's incubator baseline in *Success Metrics*, scaled by the WAL-to-model ratio Phase 5 measures on the Bibles, about 10 GB to start; more when DEV-7938 keeps two models); for stage and prod, whether the VM has the memory for `deploy_memory` of at least 3G beside its other stacks | Balduin, Samuel | before Phase 6 (Why mid-plan: Phases 0 to 5 do not need the answer) | Infrastructure is Samuel's |
| H3 | Dominique reviews and merges the dsp-incubator pull request of Phase 0b | Balduin, Dominique | before Phase 2 (Why mid-plan: Phase 2 copies the engine from incubator `main` at Phase 0b's merge commit, which exists only once Phase 0b has run) | Merging is the owner's decision |
| H9 | Dominique reviews and merges the dsp-incubator pull request of Phase 3b | Balduin, Dominique | before Phase 6 (Why mid-plan: Phase 6 checks the configurator's crates against the vendored pin, which is on incubator `main` only once Phase 3b is merged) | Merging is the owner's decision |
| H4 | Merge the stack in order (`gh stack merge --rebase`), then the ops-deploy pull request | Balduin | after ship | Merging is the owner's decision |
| H5 | Cut a dsp-repository release, bump `dpe` in ops-deploy's `versions/repository-stage.json`, and deploy to stage | Balduin, Samuel | after ship | Release and deploy approval |
| H6 | Ship Keller's inputs (`datei.toml` and `file-layout.xml`, produced in `dasch-swiss/083C-eHKKA`, and its file mapping from DEV-7921's upload) under `areas/deposit/vre-bridge/inputs/083C/` in a `deposit-server` release; after the bridge's next refresh on stage (Keller is on stage's allowlist), check that Keller is served at `/datei/083C` with `X-Robots-Tag`; record its rebuild time, memory and WAL peak in `docs/src/datei/operations.md` in a follow-up pull request; tell Dominique the polish can start | Balduin, Dominique | after ship | Depends on work outside this plan |
| H7 | Done: the bridge keeps a project's files from changing during a read by writing each refresh as a new generation and replacing the Ready token (`areas/deposit/ADR-0005`); Phase 5's adapter pins the generation | Balduin | — | — |
| H8 | Done: a new DPE store crate, `dpe-store`, implements `ProjectNames`; ADR-0003's rule stands | Dominique | — | — |
| H10 | Done: Keller's inputs come from a local clone of `dasch-swiss/083C-eHKKA`: its `dsp/xml` (the output of `xmlCleaning/clean.sh`) staged flat with its `da-tei/stage.sh`, and its `main`'s `da-tei/config.toml` and `da-tei/keller-toc.xml`; `create-project`, `load-toc --landing` and `rebuild` build the project, which writes its `file-layout.xml`. The checks of Phases 2, 3 and 5 take the same inputs | Dominique | — | — |

## Acceptance Criteria

- [ ] DaTEI's port in dsp-repository lists projects by their DaTEI configuration and serves a project's files by logical path from one pinned generation, with no lookup by hash
- [ ] A project delivered with flat stored names and a manifest renders the same pages as the same project under its logical paths
- [ ] A file whose hash no longer matches the layout loads with a warning naming it
- [ ] A project gets DaTEI pages when its configuration appears in `media`, with no code or deployment change, after a restart
- [ ] A hidden project's responses carry `X-Robots-Tag` and its pages the robots meta tag; no overview lists it; an Unknown project answers 404 with `no-store`
- [ ] A project's theme from `datei.toml` restyles its chrome: `{base}/{sc}/theme.css`, `{base}/{sc}/logo.svg` and the theme's fonts under `{base}/_static/fonts/` are served with their headers; a theme with a break serves its valid part and is reported in the log
- [ ] A project's pages show the name DPE's metadata gives it when the project is built, else its shortcode
- [ ] DaTEI's crates follow ADR-0003's roles and ADR-0009's edges; `datei-core` and `datei-web` name no `rusqlite`, enforced by `check-capability-deps.sh`; `just check` passes
- [ ] `access-server` reports healthy and serves DPE and CPE while DaTEI's projects build; a DaTEI project answers 503 with `Retry-After` until ready; a failing project fails alone; a restart during a build does not disable a project
- [ ] No half-built read model is ever served, and no file outside DaTEI's name pattern is deleted
- [ ] `datei-server` serves the fixture as the incubator presenter did, apart from the listed changes; Keller's and the Bibles' read models and pages match the incubator's (Phases 2 and 3)
- [ ] The incubator's configurator builds against the vendored DaTEI crates, the testcorpora tests pass against them, and `theme-check` there checks the contract the server runs
- [ ] `access-server` compresses DPE's, CPE's and DaTEI's responses
- [ ] ADR-0003, ADR-0009 and ADR-0012 describe what is in code; ARCH-MAP and the operations docs match
- [ ] The image runs DaTEI at `/datei`; the stage container has a writable read-model directory, the memory for one rebuild and Keller in `ACCESS_HIDDEN_PROJECTS`
- [ ] `just check` and `just test` pass on every pull request of the stack; `just da-tei ci` passes in dsp-incubator

## Dependencies & Risks

- **The VRE bridge** writes each project's generations, the manifest and the Ready token, and copies the shipped inputs. Keller reaches stage when its inputs ship (H6); this plan's work is testable with fixtures, not with Keller. Its project export needs a service identity in DSP-API (DEV-7936).
- **Keller's file mapping** is made by hand from DEV-7921's upload, one IRI per logical path; a generated mapping is DEV-7997.
- **Keller's configuration** is produced in `dasch-swiss/083C-eHKKA` and checked with the configurator; after Phase 3b, `theme-check` there is the server's check.
- **Stage reads the bridge's directory** read-only (`MEDIA_DATA_DIR=/vre-bridge/media`). Prod mounts no bridge directory, so no DaTEI project reaches prod until it does; that and prod's read-model mount go with H2.
- **ADR-0004's rewrite** (dsp-repository#663: end-to-end suites with JavaScript on only) decides whether DaTEI's browser checks also run with JavaScript off and whether ADR-0009 keeps its deviation; it also touches `shared/datastar`, `areas/access/CONTEXT.md` and `docs/src/repo_structure.md`, which Phases 1b, 3 and 5 edit, so whichever lands second rebases.
- **CPE** knows its projects by Ready token (`known_projects`), as DaTEI does; DaTEI also requires `datei.toml` in the generation.

## Risk Analysis & Mitigation

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| `lightningcss`, `cel` or `parcel_selectors` does not build under Bazel's musl transition | M | H | First deliverable of Phase 2, before any copy; fall back to DEV-7940 / DEV-7945 for the first two |
| The mixed read/write `ir` modules resist a clean store / store-build split | M | M | Split by function, not module; visibility makes a wrong edge a build error |
| Separating navigation's reads from its painting changes the painted rows | M | M | The Phase 2 read-model comparison covers `nav_prepared_*`; Keller's letter tables are the large case |
| Store functions leak `rusqlite` types into `datei-web` | M | M | A handle type in `datei-store`; the `check-capability-deps.sh` ban on `web` makes a leak a build failure |
| A rebuild exceeds the container's memory and kills DPE and CPE | M | H | One project at a time, after CPE's activation; `deploy_memory` raised; the marker ends a crash loop after two kills |
| The WAL or model fills the disk during a build | M | M | Old models deleted at start; a failed build cleans up; H2 sized from the Phase 5 measurement |
| A slow DaTEI query stalls DPE and CPE | L | H | All reads inside the pool's `interact`; pool checkout timeout |
| The move changes rendered output silently | M | M | Golden crawl from the pinned incubator commit, with headers; read models and `tei-compare` of Keller and the Bibles (R9) |
| The quick-xml bump changes `dpe-api-oai`'s XML | L | M | Its tests in Phase 2; DaTEI's reading was compared on Keller and the Bibles in the incubator |
| The mapping or manifest does not match the layout on real data | M | H | Keys are the layout's logical paths, compared exactly; a missing or duplicate key fails the project naming it; the bridge refuses an IRI it cannot resolve |
| The incubator and dsp-repository engines drift before Phase 3b | M | M | Phase 3b follows Phase 3 directly and vendors the Phase 3 merge; an engine change made in the incubator after the Phase 2 pin is ported before Phase 3b, and Phase 6 checks the configurator's crates hold none |
| A theme written for another contract fingerprint applies partly | M | L | One engine copy after Phase 3b; `theme-check` against that copy; the report names the project |

## Success Metrics

- Keller (083C) is served, hidden, at `/datei/083C` on stage from dsp-repository, themed, so its polish happens there.
- Baseline from the incubator: a Keller rebuild takes about 4 min 31 s, peaks at 1 to 1.9 GiB, and produces a database of about 2.5 GB. The Phase 5 measurement on the Bibles and H6's on Keller stay within the same order.
- `just check`, `just test`, `just image-smoke` and `just da-tei ci` are green on every pull request.

## References

- Decisions: DEV-7934 (*Decided 2026-11-19*) and the *Revision* table; project P-DEV-396; issues DEV-7549, DEV-7574, DEV-7935, DEV-7937; DEV-7616 (dsp-repository#606); DEV-7919 (hidden projects); DEV-7786 (Unknown project); DEV-7499 (baseline headers)
- Out of scope: DEV-7938 (`media` announces new generations; keep and swap read models), DEV-7939 (views over plain structs), DEV-7940 (`cssparser`), DEV-7945 (drop `cel`), DEV-7997 (a generated file mapping)
- ADRs: `docs/adr/0003-one-modulith-per-area.md`, `0004-hypermedia-frontends.md`, `0007-cpe-joins-the-access-area-as-its-second-capability.md`, `0008-a-reading-capability-may-keep-a-derived-read-model.md`, `0009-datei-joins-the-access-area-as-its-third-capability.md`, `0012-build-time-inputs-come-through-two-channels-one-consumer-each.md`, `0013-authorisation-is-decided-centrally-and-enforced-locally.md`; `areas/deposit/ADR-0005`; `docs/adr/CLAUDE.md`
- Prior plan: `docs/specs/2026-10-21-media-minimum/01-feat-media-minimum-plan.md` (no list operation on the port)
- The bridge and the stand-in: `shared/stand-in/src/lib.rs`; `areas/deposit/vre-bridge/core/src/datei.rs`; `areas/deposit/vre-bridge/inputs/`; `areas/access/media/CONTEXT.md` (*Serve DaTEI*)
- CPE as template: `areas/access/cpe/server/src/lib.rs`, `activation.rs`, `unavailable.rs`, `request.rs` (`robots_for_hidden_projects`), `static_files.rs`, `assets.rs` (`ASSET_CSP`); `areas/access/server/src/serve.rs` (`app`, `assemble`, `mount_cpe`, `activate_in_background`, the baseline headers, `no_source_outside_the_tests_writes_cpes_base`); `areas/access/media/store/src/lib.rs`; `shared/names` (the strict name check); `areas/access/CONTEXT.md` (*Hidden project*, *Unknown project*, *Released*)
- DaTEI today: `dsp-incubator/da-tei/crates/datei-engine/src/files/`, `rebuild.rs`, `viewer/` (`nav_prepare.rs`, `dt_printer.rs`), `ir/readonly.rs`, `ir/schema.rs`, `ir/nav_prepared.rs`, `chrome_contract.rs`, `chrome_theme.rs`, `output/bundled_fonts.rs`, `output/svg_sanitise.rs`; `crates/datei-presenter/src/serve.rs`, `serve/theme.rs`, `serve/unit_list.rs`, `serve/chrome.css`, `datastar.rs`, `search_service.rs`, `serve/search.rs`; `crates/da-tei/src/files/directory.rs`, `rebuild.rs`, `replace.rs`; `docs/architecture/file-port.md`, `file-layout.md`, `rebuild.md`, `reproduction.md`, `chrome-theme.md`; `dsp-incubator/cpe/vendor/README.md`, `cpe/tools/vendor.sh`, `cpe/docs/adr/0013-new-projects-are-prototyped-against-a-vendored-monorepo-cpe.md`
- Earlier moves: `docs/specs/2026-10-11-move-cpe-store-web-server/` (journal: deferrals and side findings), `docs/specs/2026-11-17-bazel-migration/`
- Learnings: `docs/learnings/test-setup/insta-snapshot-accept-by-rename-keeps-assertion-line.md`, `docs/learnings/build-errors/crates-hub-aliases-are-manual-wildcard-builds-nothing.md`, `remote-download-minimal-leaves-toplevel-outputs-remote-in-ci.md`, `publish-build-trusts-nothing-a-pull-request-can-write.md`; `docs/learnings/test-setup/env-gated-live-tests-pass-vacuously.md`; `dasch-specs/learnings/best-practices/maudfmt-adoption-no-check-mode-and-clippy-gotchas.md`; `dsp-incubator/cpe/docs/learnings/best-practices/proving-a-move-only-refactor-byte-identical-takes-more-than-snapshots.md`, `dsp-incubator/cpe/docs/learnings/build-errors/bare-cargo-commands-at-a-virtual-workspace-root-cover-every-member.md`
- External: SQLite WAL (`https://sqlite.org/wal.html`), temporary files (`https://sqlite.org/tempfiles.html`), URI parameters (`https://sqlite.org/uri.html`)
- Operations: `docs/src/bazel.md`, `docs/src/cpe/operations.md`, `docs/src/deployment.md`; `ops-deploy/repository.yml`, `ops-deploy/deposit.yml`
