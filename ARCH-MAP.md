---
dune_map: true
schema_version: 2
date: 2026-12-21
---

# Architecture Map

## Overview

`dsp-repository` is a Rust monorepo (built by Bazel, ADR-0001; `dsp-cli/Cargo.toml` is the one Cargo manifest, kept for crates.io) of
server-rendered hypermedia services on Axum + Maud + Datastar, plus the crates they share.
Two deployables exist, one per area composition root, each on its own origin: `access-server`
(`areas/access/server`) serves **DPE**, the public read-only Discovery and Presentation
Environment, **CPE**, the project-specific presentations under `/cpe` (ADR-0007), and **DaTEI**, the TEI
editions under `/datei` (ADR-0009);
`deposit-server` (`areas/deposit/server`) serves the authenticated **metadata editor**,
**identity** (`areas/deposit/ADR-0004`) and the **VRE bridge**'s page for DaSCH members (`areas/deposit/ADR-0005`, `areas/deposit/ADR-0007`). The capabilities share `shared-metadata` (the research-metadata contract), `shared-names` (the shortcode and file-name rules), `shared-stand-in` (the stand-in layout and the Ready token, reading side), `shared-rate-limit` (the rate
limiters' client-IP key), `shared-telemetry` (the
browser-beacon collector), `shared-datastar` (typed Datastar actions), `shared-image-viewer` (the IIIF deep-zoom viewer CPE and DaTEI render) and `mosaic-tiles` (the design system), and nothing else. The
dependency arrow is one-way: `services → shared, mosaic`, and a service never imports
another service. The shared root has moved to `shared/` at the repository root, the
metadata editor to `areas/deposit/editor/` with its area's composition root `deposit-server` at `areas/deposit/server/`, and DPE to `areas/access/dpe/` (ADR-0002); Mosaic
still lives under `modules/`; `areas/access/sync` exists at its minimum, the crate `sync-store` and
the committed 0803 fixture it serves; `areas/access/media` exists at its minimum, the crate `media-store` and the
stand-in directory of deposited files it serves; `areas/access/cpe` holds its `CONTEXT.md`, the port crate
`cpe-ports`, the domain crate `cpe-core`, the component library `cpe-components`, the read-side store `cpe-store`, the store builder `cpe-store-build`, the page assembly `cpe-web`, the host crate `cpe-server`, Incunabula's project folder and CPE's shared static files, and `access-server` mounts it under its base; `areas/access/datei`
holds DaTEI's six crates (`datei-ports`, `datei-core`, `datei-store`, `datei-store-build`, `datei-web`,
`datei-server`), which `access-server` mounts at `DATEI_BASE`; the three planned components
hold only a `CONTEXT.md` at their target path. ADR-0002 places Mosaic at `mosaic/` at the root,
beside `shared/`, `vitrinli/` and `chischtli/` (not yet in code), so read the globs here as current state.
`dsp-cli/` is a sixth root, outside the `services → shared, mosaic` arrow entirely (ADR-0002): it is a client of every area rather than a member of one, no area depends on it, and it depends on no area
crate. Vocabulary: root [`CONTEXT.md`](CONTEXT.md)
(the context index and the shared contract terms), `areas/deposit/editor/CONTEXT.md`, `areas/deposit/identity/CONTEXT.md`,
`areas/deposit/vre-bridge/CONTEXT.md`,
`areas/access/CONTEXT.md`, `areas/access/cpe/CONTEXT.md`, `areas/access/sync/CONTEXT.md`,
`areas/access/media/CONTEXT.md`, `areas/access/datei/CONTEXT.md`,
`areas/archive/CONTEXT.md`, `vitrinli/CONTEXT.md`,
`chischtli/CONTEXT.md`, `dsp-cli/CONTEXT.md`. Decisions: [`docs/adr/`](docs/adr/).

## Components

### areas/access/dpe

- **Paths:** `:(glob)areas/access/dpe/**`, `:(glob)areas/access/CONTEXT.md` (the Access Area's
  vocabulary, DPE's until it is split; CPE's own terms are in `areas/access/cpe/CONTEXT.md`)
- **Purpose:** The Discovery and Presentation Environment — the Access Area's first service.
  Five crates: `dpe-core` (view model, the `Corpus` value that owns the lazily-loaded caches,
  filesystem repositories, the reader of the committed record dumps), `dpe-api-oai` (OAI-PMH 2.0), `dpe-web` (Maud pages
  and components), `dpe-store` (DPE's answers to another capability's ports: today DaTEI's `ProjectNames`
  over DPE's project metadata), `dpe-server` (a library: routes, page shell, Datastar SSE fragments, config,
  the `validate` logic; the binary is areas/access/server's). Also owns the published **corpus** under `server/data/` (projects, persons and
  organizations, whose sizes `corpus-manifest.json` records; plus 5 clusters, 3 record
  dumps, two lookup tables) and the cover images under `public/assets/images/`.
- **Key entities:** `Project`, `ProjectQuery`, `VALID_TABS`, `all_projects`,
  `project_by_shortcode`, `cover_image_url`, `ClusterRaw`, `ClusterRef`, `CollectionRef`,
  `ProjectRepository` / `FsProjectRepository`, `RecordRepository` / `FsRecordRepository`,
  `OaiRecord`, `CachedContributorLookup`, `resolve_inputs`, `records_for_shortcode`,
  `project_oai_identifier`, `oai_handler`, `OaiState`, `RenderContext`, `build_router`,
  `tab_fragment_handler`, `search_fragment_handler`, `results_fragment_handler`, `record_file_handler`, `HeadExtras`,
  `SHARED_COVERS`, `resolve_cover_url`,
  `landing_page` / `LandingPage` / `render`, `Corpus` / `CorpusSettings`, `Dpe`, `DpeConfig`,
  `DpeProjectNames`, `Dpe::project_names`
- **Public interface:** the HTTP routes of `dpe-server` (`/dpe/projects`, `/dpe/projects/{id}`,
  `/dpe/projects/{id}/metadata.jsonld` and `/dpe/projects/{id}/metadata.datacite.json`,
  `/dpe/projects/{id}/tab/{tab}`, `/dpe/projects/search` and `/dpe/projects/results` (the facet form) as SSE, `/dpe/records/{shortcode}/{record_id}/file`,
  `/dpe/oai`, `/dpe/api/v2/projects[/{id}]`, `/dpe/about`, the permanent redirects from `/`, `/dpe`
  and `/dpe/` to `/dpe/projects`, and from `/dpe/projects/` and `/dpe/projects/{id}/` to the same path
  without the trailing slash (query string kept), `/ark:/72163/1/{shortcode}` when `ark_resolver_base_url`
  is set, and a `ServeDir` fallback for static assets: DPE answers every path outside `CPE_BASE`, `/`
  included); to areas/access/server only,
  `dpe-server`'s library surface `DpeConfig`, `Dpe::{new, router, warm, project_names}`, `validate`,
  `normalize_page_url`, which names no `dpe-core`/`dpe-web`/`dpe-api-oai`
  type except through `project_names`, whose `DpeProjectNames` the root sees only as DaTEI's
  `datei_ports::ProjectNames`; and the corpus files under `server/data/`, which the editor consumes as an image-baked
  snapshot through `EDITOR_DATA_DIR`. No `dpe-*` crate other than `dpe-server` is depended on by
  any crate outside this component, and `dpe-server` only by areas/access/server (**structure**: `visibility`).
  The corpus is the `//areas/access/dpe/server:corpus` filegroup, granted to DPE's crates, `areas/access/server`,
  the editor's crates and `areas/deposit/server`: the one target that crosses areas (ADR-0002).
- **Local-context kit:** `areas/access/dpe/CLAUDE.md`, `areas/access/dpe/server/src/router.rs`,
  `areas/access/dpe/server/src/shell.rs`, `areas/access/dpe/core/src/lib.rs`,
  `areas/access/dpe/core/src/project.rs`, `areas/access/dpe/server/src/fragments.rs`,
  `areas/access/dpe/api-oai/src/lib.rs` (the OAI crate's whole surface; the contract it reads is
  shared/metadata's own kit). The kit is at its seven-file budget, so
  `areas/access/dpe/server/src/lib.rs` (the `Dpe` surface the composition root mounts, and the
  one production `Box::leak` of the corpus) is named here rather than added.
- **Depends on:** areas/access/datei (`dpe-store` only, `datei-ports` to implement `ProjectNames`: the one
  permitted capability-to-capability edge, ADR-0003), shared/metadata (`dpe-core`, `dpe-api-oai`, `dpe-web`, `dpe-server`), shared/fair (`dpe-api-oai`, `dpe-server`), shared/rate-limit
  (`dpe-server`), shared/telemetry
  (`dpe-server`, `traceparent.rs`), shared/datastar (`dpe-web`), modules/mosaic (`dpe-web`, `dpe-server`); third-party: axum, tokio,
  tower / tower-http / tower_governor, maud, datastar, figment, serde / serde_json, quick-xml,
  jiff (`dpe-api-oai`), futures and urlencoding (`dpe-server`, `dpe-web`), unicode-normalization
  (`dpe-web`, the project search's accent folding), opentelemetry /
  tracing-opentelemetry, tower-livereload and notify (`dpe-server`'s `dev` feature, which
  `access-server`'s `dev` feature turns on); dev: insta (`dpe-server`)
- **Used by:** areas/access/datei (through `ProjectNames`, which `dpe-store` implements; `Dpe::project_names()`
  hands it to the root, which passes it to `Datei::activate`); areas/access/server (`dpe-server`'s library
  surface only: `serve.rs::assemble` merges `Dpe::router()` and nests CPE's and DaTEI's routers beside it; `validate.rs` calls
  `dpe_server::validate`; its image `//areas/access/server:image` packs `//areas/access/dpe:public`,
  `//areas/access/dpe:css` and the corpus); the fuzz targets in `server/fuzz/` inside the component
  (`cc_fuzz_test` over `testonly` shims) read `dpe-core`; areas/deposit/editor and areas/deposit/server — data
  only, never code: the corpus filegroup is `data` of the editor crates' tests, `//areas/deposit/server:image`
  packs it at `/app/server/data` (`EDITOR_DATA_DIR`), and the editor's tests read it through
  `editor_core::checkout_dpe_data_dir()` (`DPE_DATA_DIR`, the one Rust definition of the path); shared/metadata's and shared/fair's
  committed-data tests live here (`core/src/temporal_enrichment_cache.rs`,
  `api-oai/src/metadata/corpus.rs`); `editor-pull-requests` writes the corpus through a pull request
  (see **Durable state** below), still never through a `dpe-*` import
- **Boundary rules:**
  - Never depends on an `editor-*` crate; the editor never depends on a `dpe-*` crate
    (**structure** for both sides: no target grants the other area; the corpus filegroup is the one
    cross-area grant, data only, ADR-0002).
  - areas/access/server depends on `dpe-server` only, never on `dpe-core`, `dpe-web` or
    `dpe-api-oai` (**structure**: none of those grants `//areas/access/server`; ADR-0007).
  - DPE's router ends in a `ServeDir` fallback, so another capability's router is nested under its
    base, never merged with DPE's (`access-server`'s `serve.rs::mount`; **static-analysis** via
    its unit tests).
  - `dpe-store` depends on `dpe-core` and `datei-ports` only and is granted to `dpe-server` alone
    (**structure**: `visibility`).
  - `dpe-api-oai` depends on `dpe-core` and `shared-*` crates only — never on `dpe-web` or
    another API crate (**structure**: `dpe_web` grants `dpe-server` alone).
  - `dpe-web` holds views only and uses no web framework: the handlers are `dpe-server`'s
    (**static-analysis**: `check-capability-deps.sh`, a `web` crate beside its capability's
    `server` crate, read from its `BUILD.bazel`).
  - The editor's path is `ProjectRaw` → draft → `ProjectRaw`, never through `dpe_core::Project`,
    whose `From` impls are lossy on `url` and `clusters` (**review**).
  - Every `<a>` enhanced by Datastar keeps a working `href`, which a crawler follows and a copied link opens
    (**static-analysis** for the tab links — `tab_link_carries_both_the_page_href_and_datastar_get` and the `?tab=`
    test in `shell.rs`; **review** elsewhere).
  - What a client without script reads is the first response, tested over plain HTTP in `dpe-server`'s handler
    tests (`shell.rs`, `fragments.rs`); the Playwright suite in `web-e2e-tests/` runs with JavaScript on only
    (ADR-0004; **review** that a new page or link gets such a test).
  - The full page and the SSE fragment render `#project-tabs` through the same function
    (**static-analysis** — a test pins it).
  - `PreEscaped` has exactly three sanctioned sites: the Mosaic `IconData` SVG, the leading
    newline the Mosaic `textarea` writes back, and the JSON-LD splice in
    `server/src/metadata.rs`, whose only permitted input is `shared_fair`'s `script_safe_json`
    (**static-analysis** — a test in `dpe-server` greps every file under its own `src/` so
    `PreEscaped(` appears exactly once in the crate). The first two splice a constant. The
    search-query echo in `fragments.rs` stays an auto-escaped splice (**review**).
  - Page, fragment and API routes live in `server/src/router.rs`, un-layered: `build_router`, plus
    the rate-limited `/dpe/oai` and representation routes that `rate_limited_router[_with]` builds
    in the same file and `build_router` merges in;
    the OTel layers and the two untraced routes, `/healthz` and `POST /telemetry/collect`, are
    areas/access/server's.
  - No process-global state: the corpus, the OAI base URL and the placeholder flag are values
    (`Corpus`, `OaiState`, `RenderContext`, `AppState`) built from `DpeConfig` by `Dpe::new`; no
    `static` `OnceLock`/`LazyLock` outside `#[cfg(test)]` (**review**; ADR-0007).
- **Durable state:** the corpus under `server/data/`. `projects/` has **two writers** — hand
  edits and `editor-core`'s `canonical_round_trip` test under `CANONICALIZE_PROJECT_FILES=1`,
  which is the canonical formatter, so the second writer is the intended one. `records/` has
  **one writer**, `just fetch-records` (production API, explicit bearer, shortcodes in the
  `justfile`'s `RECORD_SHORTCODES`); `dpe_core::record_cache` only reads what is committed. The
  two lookup tables are written by `scripts/*.py`. Cover images: drop-at-path, hand-written; BEOL's sub-projects
  `0801a`–`0801e` fall back to `0801.webp` through `dpe_core`'s explicit `SHARED_COVERS` table (an own cover wins).
  `editor-pull-requests` is a further writer of `projects/`, the first automated writer of `persons/`
  and `organizations/`, and a second writer of `temporal-coverage-enrichment.json` and
  `corpus-manifest.json` — but never in place: it writes a disposable checkout on an
  `editor/<shortcode>` branch, and the gate between that and anything served is the pull
  request it opens plus a human merge (**static-analysis** via `canonical_round_trip`,
  `every_committed_temporal_coverage_resolves` and `the_corpus_is_the_whole_published_set`, all of
  which run on it because it is opened with `secrets.GH_TOKEN`; then **review**).
  The `Corpus`'s instance `OnceLock` caches load once per process and never invalidate.
  `scripts/build-coverage-vocabularies.py` reads `projects/`'s place and period references to derive the editor's
  bundled picker options, so a new reference needs that regeneration (**static-analysis** — the editor's drift tests,
  which also run on `editor-pull-requests`' pull requests: one publishing a place or period a depositor typed outside
  the lists stays red until the bundles are regenerated on its branch).
- **Fingerprint:** `fa4f09733b6c`

### areas/access/server

- **Paths:** `:(glob)areas/access/server/**`
- **Purpose:** The Access Area's composition root (ADR-0003, ADR-0007): the one binary,
  `access-server`, holding wiring only — CLI, config loading, OTel and Pyroscope init, the OTel
  layers, the baseline response headers, the Access Area's one compression layer, the untraced routes, and mounting
  each capability's router. It merges DPE's router and nests CPE's at CPE's base (ADR-0007) and DaTEI's at
  `DATEI_BASE` (ADR-0009), constructs `sync`'s and `media`'s adapters of CPE's two ports over `SYNC_DATA_DIR` and
  `MEDIA_DATA_DIR`, `media`'s adapter of DaTEI's file port and DPE's of its name port, and has CPE and then DaTEI
  activate over them in the background, after the listener is bound.
- **Key entities:** `app`, `App`, `try_mount`, `assemble`, `mount`, `mount_cpe`, `name_span_by_cpe_route`,
  `activate_in_background`, `activate_datei_in_background`, `datei_config`, `datei_base_refusal`, `NOT_DATEIS`,
  `datei_hidden`, `serve`, `ShutdownOnDrop`,
  `cpe_setup_from_env` (CPE's configuration and data directories, for both verbs), `validate` (the verb), `DEFAULT_SYNC_DATA_DIR`, `DEFAULT_MEDIA_DATA_DIR`, `data_dir`, `poll_interval`, `parse_hidden_projects`, `shutdown_signal`,
  `init_otel`, `init_pyroscope`, `install_tracing_panic_hook`, `TELEMETRY_NAME`, `hidden_projects_from_env`, `CpeSetup`,
  `RETRY_AFTER_POLLS`, `Cli`, `Commands`, `healthcheck` and `is_allowed_healthcheck_url` (in `cli.rs`); the
  `access_server_dev` binary (the `dev` feature, over `dpe_server_dev`); `datei_bridge_fixture` (in the `testonly` package
  `testing/`, a library and its writer binary: a DaTEI project in the VRE bridge's layout, for the tests and
  `just datei-fixture`)
- **Public interface:** the `access-server serve | validate <data_dir> [--inputs <dir>] [--must-serve <shortcode>…] | healthcheck [--url <url>]` CLI
  (`--must-serve` repeatable and comma-separated, each value upper-cased and checked as a shortcode; `--url` defaults
  to `http://localhost:8080/healthz`, loopback only);
  `/healthz` and `POST /telemetry/collect` (untraced), every route DPE's router carries, and every
  path under `Cpe::base()` (`CPE_BASE`, `/cpe` in the image), which is CPE's, and every path under
  `Datei::base()` (`DATEI_BASE`), which is DaTEI's. `DPE_SITE_ADDR`,
  `SYNC_DATA_DIR`, `SYNC_POLL_SECS`, `MEDIA_DATA_DIR`, `MEDIA_POLL_SECS` and `ACCESS_HIDDEN_PROJECTS` are read here (an empty data directory variable is unset;
  the Hidden projects' shortcodes are handed to each capability that presents projects, CPE's
  `CpeConfig::hidden_shortcodes` and DaTEI's `DateiConfig`), and `DPE_ENV`, `OTEL_EXPORTER_OTLP_ENDPOINT` and
  `PYROSCOPE_ENDPOINT` by `observability.rs`; the other `DPE_*`, `CPE_*` and `DATEI_*` by the capabilities'
  own configurations. `MEDIA_POLL_SECS` × `RETRY_AFTER_POLLS` is DaTEI's `DateiConfig::retry_after`, handed to `DateiConfig::from_env`, as
  `SYNC_POLL_SECS` × `RETRY_AFTER_POLLS` is CPE's retry delay. The
  Docker image stays `daschswiss/dpe`.
- **Local-context kit:** `areas/access/server/CLAUDE.md`, `areas/access/server/src/serve.rs`,
  `areas/access/server/src/observability.rs`, `areas/access/server/src/validate.rs`, `areas/access/server/BUILD.bazel` (its `deps`, the
  image's data layer and `env`), `areas/access/dpe/server/src/lib.rs`, `areas/access/cpe/server/src/lib.rs`
  (at its seven-file budget; next reads: `src/cli.rs` for the verbs, `docs/adr/0003-one-modulith-per-area.md`)
- **Depends on:** areas/access/dpe (`dpe-server` only, its `project_names()` among it), areas/access/cpe
  (`cpe-server`, and `cpe-ports` for the trait of the adapter it hands over; never `cpe-store`), areas/access/datei
  (`datei-server`, and `datei-ports` for the traits of the adapters it hands over; its tests also
  `datei-ports-fake`, `datei-core-testing` and `datei-store-build-testing`), areas/access/sync (`sync-store`, to
  construct `LiveArchiveProjection`), areas/access/media (`media-store`, to construct `LiveDepositedFiles` and
  `LiveDateiFiles`), shared/rate-limit (`RightmostXffKeyExtractor`), shared/telemetry, shared/stand-in
  (the `testing/` package only, `testonly`, to write the Ready token); expected: `media`'s `server` crate once
  it has routes; third-party:
  axum, tokio, tower, tower-http (its compression with gzip and brotli among it), clap, ureq, rustls,
  tower_governor, the OpenTelemetry stack, pyroscope, tracing-subscriber
- **Used by:** — (deployment: the image `//areas/access/server:image`, built by `app_image` in
  `tools/image/defs.bzl`, published by `dpe-docker-publish.yml` and scanned through `.github/actions/build-dpe/`)
- **Boundary rules:**
  - `ACCESS_HIDDEN_PROJECTS` is read here and nowhere else (normalised and validated here, and upper-cased
    again by each capability as a guard), and handed to every
    capability that presents projects as a value in its config: CPE and DaTEI; not DPE, whose
    metadata record is public by design; each such capability keeps the four obligations of a Hidden project
    (`areas/access/CONTEXT.md`). CPE's and DaTEI's are pinned by `serve.rs`'s tests through the host and by
    `cpe-server`'s and `datei-server`'s own (**static-analysis**).
  - The image carries DPE's corpus and CPE's project folders (`server/data`, `cpe/projects`): the `image_data`
    layer in `BUILD.bazel` and the `env` of `app_image` (`DPE_DATA_DIR`, `CPE_PROJECTS_DIR`) have to agree
    (**review**; see `areas/access/server/CLAUDE.md`; `just image-smoke` only checks that the image starts and
    answers).
  - The image carries no data of `sync`'s or `media`'s and sets neither `SYNC_DATA_DIR` nor `MEDIA_DATA_DIR`;
    the deployment mounts the VRE bridge's locations (**structure**: both `data` filegroups are `testonly`, so
    the non-`testonly` `image_data` fails analysis if it lists one; the `env`, **review**, as no test reads it).
    The PR preview's `image_preview` adds both fixtures and the two variables; it is `testonly` (**structure**),
    and `just image-smoke` expects 200 from its `/cpe/incunabula`.
  - Depends on each capability's `server` crate only, never a capability's `core`, `web` or
    `api-*` crate (**structure**: none of those targets lists this package in its `visibility`).
  - Depends on no crate of another area (ADR-0002; **structure**: no target of `areas/deposit` grants it).
  - Routes declared after the OTel layers are untraced, so the order in `app` is load-bearing
    (**static-analysis**: `serve.rs` tests assert the traceparent split).
  - The baseline headers (`nosniff`, `base-uri 'self'; object-src 'none'`) are layered once, in `assemble`, with the
    OTel layers, and with `if_not_present`: a capability overrides one only by setting that header on its answer,
    as CPE's SVGs and DaTEI's `logo.svg` do (**static-analysis**: `serve.rs` tests pin every answer kind and
    `/healthz` without them).
  - Compression (gzip and brotli) is layered once, in `assemble`, inside the OTel layers, for DPE, CPE and DaTEI
    alike, never for a `font/*` answer, `/healthz` or `/telemetry/collect`; no capability compresses its own answers
    (**static-analysis**: `serve.rs` tests for a DPE, a CPE and a DaTEI page and a DaTEI font).
  - No adapter or domain logic: wiring only (**review**).
  - Sets no router fallback: DPE's router carries the `ServeDir` fallback, and axum panics when
    merging two (**review**). CPE's router has a fallback too, so it is nested and never merged; a
    path outside the base is answered as with no CPE in the binary (**static-analysis**: `serve.rs`
    tests).
  - Writes no path of CPE's or DaTEI's: the mounts are `Cpe::base()` and `Datei::base()`, and without a base
    (`CPE_BASE` unset or refused; `DATEI_BASE` empty, or equal to or under `/dpe`, `/healthz`, `/telemetry`,
    `/ark:` or CPE's base) the capability is not mounted, with a log line (**static-analysis**: `serve.rs` tests,
    one of them a search of every file of this crate's `src/` for a `"/cpe` or `"/datei` literal outside a test
    module).
  - Neither CPE nor DaTEI stops or delays the binary: nothing of theirs is awaited or unwrapped in `serve`,
    activation runs on the blocking pool after the bind (DaTEI's once CPE's first activation has ended, or
    panicked, and at once without CPE), and `app` tries each mount inside its own `catch_unwind` on a clone of
    the router before it: a base the router cannot be built with leaves the others served, with one error that
    names `CPE_BASE` or `DATEI_BASE`. No base under a path of DPE's or of the binary's does that (the route keeps its
    answer); the one build known to panic is a second any-method route at exactly `<base>/`
    (**static-analysis** for the router: `serve.rs` tests hold an activation open, take the data
    directory away, mount CPE at bases that are routes and at one whose mount panics; **review** for
    `serve` itself, which no test runs).
  - `serve` never ends with DaTEI's cancellation flag unset: DaTEI's activation follows `media`'s announcements
    until the flag is set (or `media`'s adapter drops its listener), and the runtime waits for it at exit. The
    shutdown signal sets the flag before the graceful shutdown completes, so a build stops while connections
    drain, and `serve` sets it again from its `ShutdownOnDrop` guard however it ends (**review**: no test runs
    `serve`).
  - Depends on `cpe-server` and `cpe-ports` and on no other CPE crate, and on `datei-server` and `datei-ports`
    and, in tests only, DaTEI's `testonly` libraries (**structure**: only those targets grant this package). `sync-store` and `media-store` grant it as the composition root; other
    capabilities see only their `testonly` variants (**structure**).
  - The OTel tracer name and Pyroscope application stay `dpe-server`, the `service.namespace` and
    collector scope `dpe`: DPE's telemetry identity, not this crate's name (**review**). CPE's and DaTEI's
    requests are traced under it, each span named by the route template (CPE's as CPE reports it, DaTEI's as
    axum matched it, `GET /datei/{project}/{view}`; **static-analysis**: `serve.rs` tests), never by a path
    that matched no route.
- **Durable state:** none.
- **Fingerprint:** `352c280ee864`

### areas/deposit/editor

- **Paths:** `:(glob)areas/deposit/editor/**`
- **Purpose:** The metadata editor — the Deposit Area's first service. Five crates:
  `editor-core` (the draft model, the form's field registry with its obligation and per-field
  submit rules, the format findings computed from a draft at render (`editor_core::form::format`, in the
  handlers' `view()`), the submit and approve gate sequences (`editor_core::submission`,
  `editor_core::review`), validation, the canonical project and entity writers, a created project's seeded draft with its
  derived `id`/`pid` (`editor_core::creation`), the bundled vocabularies the pickers search
  (`editor_core::disciplines` over `core/data/snsf-disciplines.json`, `editor_core::vocabulary` over
  `core/data/{places,periods}.json`), the persistence ports),
  `editor-ports` (what the editor asks of identity: `Actor` with its groups, `rdu`, `depositor` and
  `staff`, `Authenticator`, `UserDirectory` and their fakes), `editor-store` (the SQLite implementation
  of the persistence ports, the file `editor.sqlite`, and `LiveOpenWork` behind
  `identity-ports`: open drafts, open submissions, `unknown_projects` over `created_projects`
  and a second load of the published set, and `pending_reviews` over `count_pending`), `editor-web` (the editor's HTTP surface: pages, the form's rendered widgets,
  the handlers (which map each submit and approve refusal to its message)
  and route table, the extractors (`Authenticated` and `Rdu`, which yield only `rdu` or `depositor`, and `AnyAccount` for `/`
  alone, which answers each account: sign-in, `/editor/projects`, or `/vre-bridge`), the startup loaders and reconcile,
  behind the `Editor` facade; the document shell around the pages is the area's
  `deposit-shell`, below), `editor-pull-requests` (the CI binary that turns an approved record into a
  pull request against this repository — outside the service's request path, and the only crate
  here that writes anything under `areas/access/dpe/`).
  Depositors edit their projects section by section; RDU creates a project the published set
  does not carry yet, and reviews field by field; approve
  writes an approved record, which the pull-request run publishes as a pull request. The Deposit
  Area is three capabilities, `identity`, `editor` and the VRE bridge, under the composition root
  `deposit-server` (`areas/deposit/server`, below; `areas/deposit/ADR-0004`), with identity's four crates in
  `areas/deposit/identity`, the area shell in `areas/deposit/shell` and the VRE bridge in
  `areas/deposit/vre-bridge/` (below; `areas/deposit/ADR-0005`).
- **Key entities:** `ProjectDraft`, `ProjectState`, `SubmissionState`, `ReviewState`,
  `FieldReview`, `Decision`, `ProposalDecision`, `EntityProposal`, `Transition`, `PublishedProjects`, `Agents`,
  `EditorRepositories` (behind `EditorState.editor`), `ReviewRoundRepository`, `RecordClassification`, `classify_record`,
  `editor_core::form::registry::{FIELDS, SECTIONS, Field}`, `form::Shape`, `sections_for`, `fields_for`,
  `Section::has_editable_field`, `form::ChoiceSet::Languages`, `editor_core::languages::{LANGUAGES, canonical_code}`,
  `editor_core::countries::{COUNTRIES, CANTONS, SWITZERLAND, takes_canton}`,
  `ProjectState::explanation_for`, `editor_web::state_badge`, `AgentScope::get_proposed_first`, `entity::{entity_label, entity_labels, Precedence}`,
  `editor_web::form::INTENT`, `editor_core::submission::{check, SubmitRefusal}`, `editor_core::review::{approval, ApproveRefusal}`,
  `SubmissionState::is_pending`,
  `proposals::proposal_for`,
  `apply`, `write_project`, `write_entity`, `normalize_shortcode`, `Actor`, `Authenticator`,
  `UserDirectory`, `Account`, `Authenticated`, `Rdu`, `AnyAccount`, `Group`, `Groups`, `shell::root`, `LiveOpenWork`, `Editor`,
  `EditorSettings`, `EditorState`, `handlers::Enhanced`,
  `routes`, `route_paths`, `reconcile_published`,
  `Forge`, `EditorPullRequest`, `CreatedProject`, `CreatedProjectRepository`, `Removal`,
  `editor_core::creation::{seed, reseed, shown, pid_for, pid_holder}`,
  `editor_core::form::registry::GIT_OWNED`, `editor_core::form::format::{findings, Finding, FindingKind, ValueKind, Member}`,
  `editor_core::form::registry::Field::max_chars`, `editor_core::review::published_draft`,
  `editor_web::form::widgets::{format_message, format_hint, finding_message}`,
  `editor_web::form::read::{read_only_value, Reading, NO_VALUE}` (the one read-only rendering of a stored value, by the
  field's `Shape`, which the review page, the depositor's locked and accepted fields and "Values RDU changed" share),
  `entity::find_agent`, `editor_core::form::obligation::has_value`, `Field::needed_before_publication`,
  `Agent.detail` (a person's affiliations or an organisation's alternative name, matched by `AgentScope::search`),
  `agents::proposal_agent`, `form::submit::drop_agent`, `EntityProposalRepository::withdraw_rewriting_draft`,
  `entity::origin::Origin`, `handlers::navigate`,
  `Account::home`, `Viewer::bridge_link`, `Groups::holds_rights`, `Actor::may_reach`,
  `editor_core::disciplines::{snsf, snsf_row, snsf_text, search}`, `form::{SNSF_KIND, stored_kind}`,
  `registry::source_label`, `Field::vocabulary`, `editor_core::vocabulary::{List, Entry, Match, list_for, search}`,
  the picker intents rewritten into posted pairs by `widgets::apply_picker_intents` (`choose-agent`, `add-agent`,
  `pick`, `remove-role`) and those that re-render or redirect (`change-agent`,
  `propose-changes`; `docs/src/editor/routing.md`), `widgets::Rows.vocabulary_path` (`None` on the entity form and the
  review surface, which render the same controls without a search)
- **Public interface:** the HTTP routes of `editor-web`'s route table, each a full path under the editor's base `/editor`
  (`deposit_shell::apps`) but `/` and `/api/v1/approved-records` (`/` (by group: a redirect to `/login`, `/editor/projects` or
  `/vre-bridge`), `/editor` and `/editor/` (a `303` to `/editor/projects`), `/editor/projects`, `/editor/projects/{shortcode}`,
  `/editor/projects/{shortcode}/sections/{section}` and its row-action `POST`s, the type-ahead fragments
  `/editor/projects/{shortcode}/sections/{section}/{agents,vocabulary}` (`GET`, never writing),
  `/editor/projects/{shortcode}/entities/{proposal}` and its row-action `POST`s, its `…/agents` fragment, `/editor/review`, `/editor/review/{shortcode}` and its row-action `POST`s,
  `/editor/approved`, `/editor/approved/{id}/discard`, `/editor/states`, `/editor/projects/new` and
  `/editor/projects/{shortcode}/remove` (RDU only; `/editor/projects/new` matches before `/editor/projects/{shortcode}`,
  and `new` is refused as a shortcode),
  `GET /api/v1/approved-records`), served only through
  `Editor::router`, which `deposit-server` merges with identity's; the
  `editor-pull-requests` CLI (no arguments; one job-summary row per record), invoked only by
  `.github/workflows/open-editor-pull-requests.yml`. The `editor_web` library for the root
  (`Editor::{start, router}`, `EditorSettings`, `route_paths`;
  `Editor::for_test` and `test_support`
  behind `test-support`); its header shows a quiet link to the VRE bridge to any account in `staff`
  (`Viewer::bridge_link`), and its status pages link each viewer's `Account::home`. The `editor_store` library for the root (`Database`, `Source`,
  `LiveOpenWork::new(Arc<dyn EditorRepositories>, Option<&Path>)`; `test_support`'s plain-value seed helpers and row readers behind
  `test-support`). The `editor_ports` library, which `identity-store` implements. Outside this
  component only `deposit-server` and `identity-store` (on `editor-ports`) depend on an `editor-*` crate.
- **Local-context kit:** `areas/deposit/editor/CLAUDE.md`, `areas/deposit/editor/web/src/lib.rs`,
  `areas/deposit/editor/web/src/routes.rs`, `areas/deposit/editor/web/src/handlers/auth.rs`,
  `areas/deposit/server/src/router.rs`, `areas/deposit/editor/core/src/form.rs`,
  `areas/deposit/editor/store/src/lib.rs`. The kit is at its seven-file budget; the next reads
  are `core/src/form/registry.rs` (a form change), `core/src/status.rs` (project state), `core/src/creation.rs` (a created project),
  `core/src/form/format.rs` (a format rule), `core/src/vocabulary.rs` (a picker list),
  `ports/src/lib.rs` (what identity answers) and `docs/src/editor/{publishing-to-git,architecture}.md`.
- **Depends on:** shared/metadata (`editor-core`, `editor-web`, `editor-pull-requests`),
  shared/rate-limit (`editor-web`), shared/telemetry (`editor-web`: `is_valid_traceparent`),
  shared/datastar (`editor-web`), shared/instant (`editor-core`, `editor-store`, `editor-web`),
  modules/mosaic (`editor-web`), areas/deposit/shell (`editor-web`),
  areas/deposit/identity (`editor-store` on `identity-ports` alone, the port it answers;
  `editor-web` and `editor-core` on no identity crate; `editor-ports` on `std` alone); areas/access/dpe's corpus as data (see above),
  never its code (the bundled `places.json` and `periods.json` are derived from that corpus's references plus a
  ChronOntology mirror fetched at build time) — `editor-pull-requests` additionally *writes* that corpus, through a pull request
  and never at runtime (`docs/src/editor/publishing-to-git.md`); build-time only: the editor's `:css` target
  scans the `tailwind_sources` of `editor-web`, areas/deposit/identity (`identity-web`), areas/deposit/vre-bridge
  (`vre-bridge-web`), areas/deposit/shell and modules/mosaic; third-party: axum, maud, rusqlite
  (`bundled`) + deadpool-sqlite, tower_governor, url (`editor-core`, `form::format`), jiff, serde / serde_json,
  thiserror, uuid, tracing, urlencoding, reqwest + rustls (`editor-pull-requests`), the OpenTelemetry API and
  tracing-opentelemetry; dev: insta, sha2, tokio, tower, tracing-subscriber
- **Used by:** areas/deposit/server (`editor-web`'s facade and `editor-store`; `editor-ports`
  and the three `test-support` variants in its tests; the `:public` and `:css` targets, served and packed in its
  image), areas/deposit/identity (`identity-store` on `editor-ports`, the ports it answers)
- **Boundary rules:**
  - No setting name on a depositor's screen, and no entity id except for an entity with no name yet ("Person person-042"), as the tiebreak between two colliding labels ("Ada Lovelace (person, person-042)"), or for an id nothing resolves (the editable field adds "No person or organisation with this id", a read-only value "(not found)"); an entity is named through `entity::entity_label` or `entity_labels` with a precedence (depositor views `Proposed`, RDU review `Published`)
    (**static-analysis** — `web/tests/depositor_vocabulary.rs` rejects `person-NNN`, `organization-NNN` and
    `EDITOR_*` in rendered text, beside REQ-2.2's forbidden words; its fixtures name every entity, keep the names distinct and resolve every id, so none of the three id cases is rendered there).
  - A stored value is rendered for reading only through `form::read::read_only_value`, so the review page and the
    depositor's read-only views cannot disagree on what a value says (**review**).
  - The review page's in-place editors sit in server-rendered "Edit" `<details>` that still post when closed, and the
    vendored Datastar runs `checkValidity()` on the whole form first: a new browser validity constraint
    (`required`, `pattern`, `min`/`max`, a typed `url`/`email`/`number` input) on an editable field would let a closed
    editor block every save; the year's four-digit pattern is the one accepted (**static-analysis** — `pages/review.rs`'s
    `no_in_place_editor_carries_a_new_validity_constraint`).
  - Never depends on a `dpe-*` crate (**structure** — no target grants the other area; the corpus filegroup is the one cross-area grant, data only).
    `core/src/agents.rs` states why it avoids `dpe-core`'s process-wide caches.
  - `EDITOR_DATA_DIR` has no default on purpose: the only plausible one would be a relative path
    into DPE's tree; unset is a configured state (the PR preview runs without a snapshot), so
    nothing refuses to start (**review**).
  - Separate origin from DPE; every state-changing route is `POST` and passes the
    `Sec-Fetch-Site` same-origin check in `deposit-server`, with no exemption; a write URL also
    answers `GET` (**review**). The editor holds no credential and makes no outbound GitHub call
    (**review**).
  - `route_paths()` exports the paths of `routes.rs`'s table, so the root labels every editor
    route without a second list (**structure**).
  - Every route but `/`, `/editor` and `/api/v1/approved-records` is a full path under `/editor`, built from
    `deposit_shell::apps` (`editor_path!`, or `format!("{EDITOR}/…")` when dynamic), never mounted with axum's `nest`,
    which would strip the base from the URI the handlers read (**static-analysis** — `routes.rs`'
    `test_every_editor_route_but_the_root_ones_is_under_the_editor_base`).
  - `Editor::router` returns its routes without CSRF or tracing; `deposit-server` supplies
    both (**review**).
  - Only `editor-web`'s `handlers/`, route table, `shell.rs`, `lib.rs` and the handler tests' `fixtures.rs` use axum;
    `pages/`, `form/` and `entity/` are `fn -> Markup` (**static-analysis** — `check-views-no-axum.sh`, which
    checks every other file of the crate's `src/`).
  - `Authenticated` / `Rdu` are extractors, not middleware: a public handler is public in its
    signature (**structure**). Both refuse a Staff-only session with the 403 page; only `/` takes `AnyAccount`, and
    every route of the table states its Staff expectation (**static-analysis** —
    `test_every_editor_route_refuses_a_staff_session_with_the_403_page`). A right is asked of the
    group that grants it, never "not RDU" (**review**). The header's link to the VRE bridge shows exactly for an
    account in `staff` (**static-analysis** — `test_editor_pages_carry_the_bridge_link_exactly_for_staff_accounts`).
  - A form write takes the `Enhanced` extractor: a `POST` without the `Datastar-Request` header applies nothing
    and redirects to the page's `GET`, so no handler renders a write a second way (**review** — no test pins the
    refusal; `areas/deposit/editor/CLAUDE.md` → *Method discipline*).
  - Reader connections are `query_only=ON`; the only write path is `Database::write`, one
    connection, `BEGIN IMMEDIATE`, in each store (**structure**).
  - Every contract member is either a registry `Field` (`editor_core::form::registry`) or listed in `OMITTED`
    (**static-analysis** — `every_contract_field_is_either_placed_in_the_form_or_deliberately_omitted`).
  - Depositor-facing vocabulary is closed (REQ-2.1 / REQ-2.2): five states, no "export", "JSON",
    "transfer", "commit", "pull request" (**static-analysis** — `depositor_vocabulary.rs` plus the
    E2E pass).
  - `editor-store` has no foreign keys: the eight account columns are plain `TEXT`, and a
    deleted account leaves its id behind, which pages render as unknown (**structure**;
    `deposit-server`'s `removed_account.rs` pins the pages: **static-analysis**). Its only
    identity dependency is `identity-ports` (**structure** — `identity_ports` grants `editor-store`; no other identity target does).
  - `editor-web` sees identity only through `editor-ports`: `Authenticated` / `Rdu`
    (`handlers/auth.rs`, with its own GET-only sign-in destination over `deposit-shell`'s
    `safe_next` and its own `Cookie`-header scan) over `Authenticator`, the name reads in
    `review.rs` and `sections.rs` over `UserDirectory`; it depends on no identity crate (**structure** — no identity target grants `editor-web`). Its handler tests sign in through
    `FakeAuthenticator` (`web/src/fixtures.rs`); tests that need both capabilities are
    `deposit-server`'s.
  - `editor-ports` depends on `std` alone: it has no `deps` (**structure** for first-party crates; **static-analysis** for third-party crates, `check-capability-deps.sh`, the `ports` role), and grants `editor-web` and `identity-store`, its `test-support` variant also `deposit-server`.
  - A finding (format or length) never stops a save: it is computed from the draft at every render and never
    stored; submit refuses one in the viewer's fields, approve in every field, RDU-only included; a
    length finding is exempt where the value equals the published one
    (**static-analysis** — `sections.rs`'s autosave and Save/Add/Submit parity tests).
  - A new `Decision` or `ProposalDecision` value needs its colour in `style/main.css`, which keys the
    review form's controls on `[value='…']` (**static-analysis** — `review.rs`'s
    `every_decision_value_has_its_colour_in_the_editor_stylesheet`).
  - The missing-language check, `form::submit::{lines_without_language, LineWithoutLanguage}`, lives beside `form::format::findings` because the applier drops a multilingual line with no language, so the stored draft cannot say it was typed; such a line is refused at submit (and flagged on Save) by that check and is not a Finding.
  - `GIT_OWNED` members (`howToCite`, `legalInfo`) are not compared for a published project, and the
    pull-request run takes them from the published file (`with_git_owned`) (**static-analysis** —
    `every_git_owned_member_is_a_display_only_field`, `a_git_owned_member_is_not_a_change`).
  - A created project is removable only while it has no submission and no approved record, checked
    inside `CreatedProjectRepository::remove`'s transaction (**structure**).
  - Two request-derived redirect mechanisms: `deposit_shell::safe_next` (the sign-in destination) and
    `entity::origin::Origin` (the entity page's return path, accepting only a registry section of the viewer's
    audience and one of its agent-picker fields, else the project page, or the first section after a discard); a write's redirect is
    `handlers::navigate`, a `200` `text/javascript` body, because Datastar drops a followed `303`. A new
    request-derived redirect reuses one of the two (**static-analysis** for `Origin` — handler tests of an invalid
    target; otherwise **review**).
  - The type-ahead fragments are `GET` and never write; they answer `200` with an empty results container for a blank or
    over-long query and `404` for a field without a picker (**static-analysis** — handler tests).
  - Which list a field searches is the registry's `Field::vocabulary`; `vocabulary::list_for` only reads it
    (**structure**; the registry test `a_vocabulary_sits_on_a_field_that_holds_reference_rows` pins where a list may sit).
  - `core/data/snsf-disciplines.json` was extracted once from the prototype's `SNSF_DOMAINS` and is the list's
    source. `places.json` and `periods.json` are derived data with one writer, `scripts/build-coverage-vocabularies.py`
    (from DPE's corpus, its slim `chronontology-periods.json`, which limits the periods offered to those submit
    resolves, and the gitignored full mirror of `scripts/fetch-chronontology-periods.py`, needed only for a new
    period). Drift tests pin them: every committed SNSF code (group codes allowed) and place (by GeoNames id and
    label) is an option, every committed period reference is one verbatim, every period option resolves to a
    structured date (**static-analysis**); that places and periods equal the script's output, never hand-edited (**review**).
  - A pick posts `pick:{prefix}:{value}` and is rewritten into the row's own posted pairs before the appliers run,
    so a pick and a typed value share one write path; each POST handler calls `apply_picker_intents` first
    (**static-analysis** — the handler tests of a pick).
  - `editor_core::countries` (`COUNTRIES`, `CANTONS`) holds hand-edited lists, not registry vocabularies: the contract still types
    country and canton as free text, and a stored value outside a list is kept. Drift tests pin them against the committed organisations in
    `areas/access/dpe/server/data/organizations` (**static-analysis**); the entity save clears `address.canton` exactly when `takes_canton`
    is false (**review**).
  - Known gap: `ReviewRoundRepository::approve` compares no version, so a depositor's proposal save
    landing between `review::approval`'s read and the approve transaction is approved unchecked;
    writes to an `Accepted` row are refused (**review**).
- **Durable state:** the SQLite file `editor.sqlite` — `drafts`, `submissions`, `review_rounds`,
  `approved_records`, `entity_proposals`, `created_projects`, all `STRICT`, created by the migrations under
  `editor/store/src/migrations/` guarded by its own `PRAGMA user_version`; a merged migration is
  never edited, a schema change is a new one (**static-analysis** —
  `test_merged_migrations_are_never_edited` pins each merged migration's hash); identity's tables are in
  `identity.sqlite` (below). **Single writer:** `editor-store` through `editor-core`'s repository ports; several of
  `editor-web`'s handlers call the same port, serialized by the one writer connection, and every
  multi-table transition is one repository method. The entity route's one draft write is
  `EntityProposalRepository::withdraw_rewriting_draft` (discarding a New proposal withdraws it and drops its
  references from the project draft, `form::submit::drop_agent`, in one transaction). `review_rounds` is never updated; its rows
  are deleted only by RDU's removal of a created project. `created_projects` is written by
  `CreatedProjectRepository`: `create` (`POST /editor/projects/new`, with the seeded `drafts` row),
  `remove` (`POST /editor/projects/{shortcode}/remove`, with its draft and review rounds, withdrawing
  its proposals) and `delete_registration` (the startup reconcile, once the published set
  carries the shortcode; the draft stays).
  `approved_records` is created only by approve, never updated, and deleted by three
  paths: the startup reconcile that derives Online (`editor-web`'s `startup.rs`, inside
  `Editor::start`), approve's own transaction, which supersedes the project's earlier record, so a
  project holds at most one, and RDU's discard
  (`POST /editor/approved/{id}/discard`).
- **Fingerprint:** `9bb92558e1d1`

### areas/deposit/shell

- **Paths:** `:(glob)areas/deposit/shell/**`
- **Purpose:** `deposit-shell`, the Deposit Area's document shell (`areas/deposit/ADR-0004`):
  the document for the area's two products (`view::page`, the editor's header and footer;
  `view::bridge_page`, the VRE bridge's own header and minimal footer; one document function under both), the
  403, 404 and problem pages, the
  area's sign-in link with its one open-redirect check (`sign_in::safe_next`, `login_url`,
  `NEXT`), and the RDU-only text. A `fn -> Markup` library that both capabilities' pages are
  wrapped in; it turns nothing into a response. The header carries a role-based main menu
  (`Menu`: Projects for a depositor; Projects, Review queue with its count, Approved records
  and Accounts for RDU) with `aria-current` on the current page's item. Also the home of view
  fragments both capabilities share (`components/`): `form_card`, the white card of a
  single-form page, and `impact_card`, the danger-tint card of a confirmation before something
  is destroyed. It also declares each app's base (`apps`: `EDITOR`, `VRE_BRIDGE`, and the `editor_path!` and
  `bridge_path!` macros for a static path), from which the editor, identity's account pages and the VRE bridge build
  every route, link, form action and redirect. Staff's menu (`Menu::Staff`) is empty, and the status pages link each viewer's home
  (`Home`: `/editor/projects` for RDU and depositors, `/vre-bridge` for Staff, `/` with no viewer); `NOT_FOR_STAFF` is
  what Staff is told on an editor or identity 403, `STAFF_ONLY` what an account outside `staff` is told on the
  bridge's. The cross-links are quiet header links: the editor's header to the VRE bridge for an account in
  `staff` (`Viewer::bridge_link`), the bridge's header to the editor for one with editor access
  (`BridgeViewer::editor_link`); each is built from `apps`, checked by `deposit-server`'s
  `cross_capability::header_menu::test_every_header_menu_href_and_cross_link_is_a_declared_route`. The bridge's
  navigation is its own: `BridgeViewer.nav` is a caller-supplied `(label, href)` list, so the shell names no bridge
  route but its home.
- **Key entities:** `page`, `bridge_page`, `Viewer`, `BridgeViewer`, `Menu` (`for_role`, `items`, `home`), `MenuRole`,
  `Home` (`PROJECTS`, `START`, `BRIDGE`), `header`,
  `bridge_header`, `footer`, `minimal_footer`, `forbidden`, `not_found`,
  `unavailable`, `safe_next`, `login_url`, `NEXT`, `MAX_NEXT_LEN`, `RDU_ONLY`, `NOT_FOR_STAFF`, `STAFF_ONLY`, `form_card`,
  `impact_card`, `EDITOR`, `VRE_BRIDGE`, `editor_path!`, `bridge_path!`
- **Public interface:** the `deposit_shell` library: `apps::{EDITOR, VRE_BRIDGE, editor_path!, bridge_path!}`, `view::{page, bridge_page, Viewer, BridgeViewer, Menu (for_role, items, home), MenuRole, Home (PROJECTS, START, BRIDGE)}`,
  `pages::{forbidden::forbidden, not_found::not_found, problem::unavailable}` (each taking a `Home`),
  `sign_in::{safe_next, login_url, NEXT}`, `RDU_ONLY`, `NOT_FOR_STAFF`, `STAFF_ONLY`, `form_card`, `impact_card`; the headers and footers are private to
  `view`. No routes, no binary.
- **Local-context kit:** `areas/deposit/shell/src/lib.rs`, `areas/deposit/shell/src/view.rs`,
  `areas/deposit/shell/src/sign_in.rs`, `areas/deposit/shell/src/components/global/header.rs`,
  `areas/deposit/shell/src/apps.rs`, `areas/deposit/editor/web/src/shell.rs`,
  `areas/deposit/editor/style/main.css`
- **Depends on:** modules/mosaic (`mosaic-tiles`: the header's sign-out button, `form_card`'s card); third-party:
  maud, tracing (logs a failed review-queue count read)
- **Used by:** areas/deposit/editor (`editor-web`: `apps` for every route and link, `shell.rs` turns its pages into
  responses, `handlers/auth.rs` builds the sign-in redirect and the `Viewer` (`Menu`, `MenuRole`, `Home`,
  `NOT_FOR_STAFF`, `RDU_ONLY`), every handler module renders the
  problem page, `pages/projects.rs` uses `form_card`, `pages/approved.rs`, `pages/section.rs` and `entity` use
  `impact_card`; the editor's stylesheet scans the shell's `tailwind_sources`), areas/deposit/server (`deposit-server`:
  `shell.rs` renders the fallback 404 through `page` and `not_found(Home::START)`, `legacy.rs` takes `apps::EDITOR`; its tests render both headers), areas/deposit/identity (`identity-web`: `apps` for the depositors pages' routes and links, `shell.rs` turns its pages into
  responses, `handlers/guard.rs`, `handlers/login.rs` and `handlers/google.rs` build the sign-in redirect,
  `handlers/depositors.rs` and `handlers/google.rs` render the problem page, `pages/login.rs` and `pages/google.rs`
  use `form_card`, `pages/depositors.rs` uses `impact_card`), areas/deposit/vre-bridge (`vre-bridge-web`: `bridge_page`,
  `BridgeViewer`, `forbidden`, `not_found`, `Home`, `STAFF_ONLY`, `apps`; `vre-bridge-server`: `login_url`, `safe_next`, `Home`, `apps`)
- **Boundary rules:**
  - Depends on no capability crate, nor any workspace crate but `mosaic-tiles` and `shared-*`
    (ADR-0003) (**structure** — its `visibility` names its five consumers, `editor-web`, `identity-web`,
    `deposit-server`, `vre-bridge-web` and `vre-bridge-server`, and no capability target grants it). Has no Axum:
    each caller turns its `Markup` into a response (**static-analysis** — `.github/scripts/check-capability-deps.sh`, the
    shell's web-framework ban, read from its `BUILD.bazel`).
  - The app paths it links come from `apps`: the header menu's `/editor/projects`, `/editor/review`,
    `/editor/approved` and `/editor/depositors`, `/vre-bridge` (the editor header's cross-link, the bridge header's
    brand link), `/editor/projects` (its cross-link), and `Home`'s `/editor/projects` and `/vre-bridge`; `apps`' tests
    hold each macro's literal equal to its base (**static-analysis** — `test_each_macro_spells_its_apps_base`).
    The root's paths stay literals: `/` and `POST /logout` (header), `/` (`Home::START`), `/login` (`login_url`, and
    the two login screens `safe_next` refuses), and the assets `/logo.svg`, `/vendor/datastar.js` and `/telemetry.js`,
    which `deposit-server` serves from `areas/deposit/editor/public`. The four
    menu hrefs and both cross-links are checked in `deposit-server` (**static-analysis** —
    `cross_capability::header_menu::test_every_header_menu_href_and_cross_link_is_a_declared_route`); the rest stay **docs-only**, recorded in the crate doc.
    The bridge's navigation hrefs are the caller's, not the shell's literals, and that test renders the bridge
    header with no navigation; they are checked on the bridge's side (**static-analysis** — `vre-bridge-server`'s
    `test_every_nav_href_is_a_route`).
  - One copy of the open-redirect allowlist: every request-derived redirect target goes through
    `safe_next`, except the editor's entity return path (`entity::origin::Origin`, registry ids only; see
    areas/deposit/editor), and `login_url` interpolates without encoding only because `safe_next` admits
    unreserved characters alone (**static-analysis** — the nine `sign_in.rs` tests pin both
    together; **review** for new callers, `REVIEW.md`).
  - Its Tailwind classes ship only through `@source '../../shell/**/*.rs'` in the editor's
    `style/main.css` and the `//areas/deposit/shell:tailwind_sources` filegroup the editor's stylesheet target
  lists; moving the crate drops them silently (**review**).
- **Durable state:** none.
- **Fingerprint:** `49a717cf90cd`

### areas/deposit/identity

- **Paths:** `:(glob)areas/deposit/identity/**`
- **Purpose:** Identity's crates in the Deposit Area's `identity` capability
  (`areas/deposit/ADR-0004`). `identity-core`: accounts, sessions, login codes and mail sends
  as records and repository ports, the login rules, the session rules, the cookie names and
  `Cookie`-header scan, code and token generation, the `Mailer` trait, and Google sign-in's port
  `GoogleSignIn` with the domain gate `admit`, one pure function. `identity-ports`:
  `OpenWork`, what identity asks of the editor: an account's open drafts and submissions,
  which assigned shortcodes name no published or created project, and the review-queue count
  the header shows. `identity-store`: the SQLite file
  `identity.sqlite` behind the four ports, the mail transports, the Google adapter `GoogleOidc` over
  `openidconnect` (its mock issuer in the `testonly` target only), `LiveAuthenticator` and
  `LiveUserDirectory` behind `editor-ports`, and `LiveBridgeAuthenticator` and `LiveBridgeDirectory` behind
  `vre-bridge-ports`. `identity-web`: the login and depositor pages
  (which warn on an unknown shortcode and list Staff apart), their handlers and route table, the Google start and
  callback with `keep_callback_query_out_of_spans`, identity's own `Authenticated`/`Rdu` extractors (which yield only `rdu` or `depositor`), the `Set-Cookie` glue (`replace_session`, `session_cookie`, shared by both sign-in methods), and the
  `Identity` facade the composition root starts and mounts. An account belongs to any of three groups, `rdu`, `depositor` and
  `staff`, the DaSCH members, which Google sign-in joins and which `rdu` implies (`Groups::has`); `staff` grants
  the VRE bridge's page and nothing in identity or the editor (`areas/deposit/ADR-0007`).
- **Key entities:** `User`, `Group`, `Groups`, `holds_rights`, `Session`, `LoginCode`, `UserRepository`,
  `SessionRepository`, `LoginCodeRepository`, `MailSendRepository`, `Attempt`, `Issued`,
  `IdentityRepositories`, `RepositoryError`, `AuthConfig`, `locked_out`,
  `is_plausible_address`, `delta`, `CODE_TTL`, `SEND_WINDOW`, `MAX_CODE_ATTEMPTS`, `begin`,
  `current`, `end`, `Viewer`, `Ended`, `TOUCH_INTERVAL`, `SESSION`, `LOGIN`, `Mailer`, `Mail`,
  `MailError`, `SmtpMailer`, `ConsoleMailer`, `OpenWork`, `LiveAuthenticator`,
  `LiveUserDirectory`, `LiveBridgeAuthenticator`, `LiveBridgeDirectory`, `Identity`, `IdentitySettings`, `SmtpPassword`, `StartupError`,
  `IdentityState`, `Authenticated`, `Rdu`, `ensure_rdu`, `spawn_sweep`, `routes`, `route_paths`,
  `RecordingMailer`, `FakeOpenWork`, `OpenWork::unknown_projects`,
  `OpenWork::pending_reviews`, `GoogleSignIn`, `GoogleClaims`, `Admitted`, `admit`, `DASCH_DOMAIN`,
  `ExchangeError`, `ProviderUnavailable`, `PkceVerifier`, `Nonce`, `CsrfState`, `AuthCode`, `GOOGLE`, `GoogleOidc`,
  `GoogleSetupError`, `RETRY_INTERVAL`, `find_or_create_staff`, `Signed`, `GoogleSettings`, `CallbackQuery`,
  `keep_callback_query_out_of_spans`, `PreAuth`, `Refusal`, `replace_session`, `session_cookie`
- **Public interface:** the `identity_core` library (`records`, `repository`, `login`,
  `session`, `cookie`, `secret`, `mail`, `google`), the `identity_ports` library (`OpenWork`:
  `drafts`, `submissions`, `unknown_projects`, `pending_reviews`, which `editor-store`'s
  `LiveOpenWork` implements; `PortFuture`, `Unavailable`; `FakeOpenWork` (`with_known_projects`,
  `failing_projects`, `with_pending_reviews`, `failing_pending_reviews`, …)
  behind `test-support`) and the `identity_store` library (`Database`, `Source`, `DbError`,
  `mail::mailer`, `SmtpSetupError`, `google::{GoogleOidc, GoogleSetupError, RETRY_INTERVAL}`, `LiveAuthenticator`,
  `LiveUserDirectory`, `LiveBridgeAuthenticator`, `LiveBridgeDirectory`; behind `test-support`, `google::mock` (the mock issuer and the issuer-taking constructor), `test_support`'s plain-value seed helpers and readers (`seed_user`,
  `seed_session`, `find_user`, `UserRow`, `session_exists`, …) and `FaultyStore`) and the `identity_web` library (`Identity::{start, router}`,
  `IdentitySettings`, `GoogleSettings`, `SmtpPassword`, `StartupError`, `route_paths`,
  `keep_callback_query_out_of_spans` and `CallbackQuery` for the root's router, and `CODE_TTL` and
  `is_plausible_address` for the root's configuration check; `Identity::for_test`, `Identity::with_google`, `ISSUE_BURST` and
  `test_support::{RecordingMailer, SESSION, LOGIN}` behind `test-support`). Its HTTP routes (`/login`,
  `/login/code`, `/logout`, `/editor/depositors…` (under the editor's base, from `deposit_shell::apps`), and `/login/google` (`GET` and a rate-limited `POST`) and
  `/login/google/callback` (`GET`) when Google sign-in is configured) are served only through `Identity::router`. No
  binary.
- **Local-context kit:** `areas/deposit/identity/CLAUDE.md`, `areas/deposit/identity/CONTEXT.md`,
  `areas/deposit/identity/core/src/session.rs`,
  `areas/deposit/identity/store/src/live.rs`, `areas/deposit/identity/web/src/lib.rs`,
  `areas/deposit/identity/web/src/handlers/google.rs`,
  `docs/src/editor/authentication.md`
- **Depends on:** areas/deposit/editor (`identity-store` on `editor-ports` alone, the ports it answers; `identity-ports` on no crate at all), areas/deposit/vre-bridge (`identity-store` on `vre-bridge-ports` alone, the ports it answers), areas/deposit/shell, modules/mosaic,
  shared/instant (`identity-store`), shared/metadata, shared/rate-limit and shared/telemetry (`identity-web`); third-party: async-trait, base64,
  jiff, rand + subtle, thiserror, tracing, uuid; rusqlite (`bundled`) + deadpool-sqlite and
  lettre + rsa, openidconnect (no default features, so no `reqwest` feature; `oauth2` is pinned in
  `MODULE.bazel` only, named by no target) over reqwest, serde and tokio (`identity-store`; axum,
  base64 and serde_json for the mock issuer, test-support only); axum, maud, tower_governor, tokio, serde,
  serde_urlencoded, the OpenTelemetry API and tracing-opentelemetry (`identity-web`); external: Google's OpenID
  Connect provider (`https://accounts.google.com`: discovery, keys, the token endpoint), reached on first use, never
  at startup
- **Used by:** areas/deposit/server (`identity-web`'s facade and re-exports, `identity-store`'s
  stores and adapters; never `identity-core`, which does not grant it; its tests also take `identity_store`'s
  `test_support` and `google::mock`, and `identity_web`'s `test_support`, `Identity::for_test` and `ISSUE_BURST`),
  areas/deposit/editor (`editor-store`'s
  `LiveOpenWork` answers `identity-ports`' `OpenWork` from its tables and the published set, and
  the header's review count through `SubmissionRepository::count_pending`;
  `editor-web` on no identity crate; the editor's stylesheet scans `identity-web`'s `tailwind_sources`)
- **Boundary rules:**
  - `identity-core` has no Axum, Maud or database dependency (**static-analysis** — `check-capability-deps.sh`, reading its `BUILD.bazel`).
  - Depends on no `editor-*` crate but `editor-ports`, and no `vre-bridge-*` crate but `vre-bridge-ports` (both
    from `identity-store`), and neither
    `editor-core` nor `editor-web` depends on it: capabilities share no core (ADR-0003)
    (**structure** — `visibility`: `identity_ports` grants only `editor-store` and `identity-web`, `identity_core` only `identity-store` and `identity-web`).
  - One copy of the session rules: every caller authenticates through `session::current`,
    identity's extractor and login screens directly (`identity-web`'s `handlers/guard.rs`,
    `handlers/login.rs`), the editor through `LiveAuthenticator` and the VRE bridge through
    `LiveBridgeAuthenticator`, each its consumer's only caller (**review**).
  - `identity-ports` depends on `std` alone: on no crate at all (**structure** for first-party crates, its `BUILD.bazel` has no `deps`; **static-analysis** for third-party crates, `check-capability-deps.sh`, the `ports` role).
  - `identity-web` depends on no `editor-*` crate: the removal confirmation's open work, the
    unknown-shortcode check and the header's review count come through `identity-ports` (**structure** — `editor_ports` grants `identity-store` and `editor-web` alone; its `test-support` variant also
    `deposit-server`). Only its `handlers/`,
    route table, `shell.rs`, `lib.rs` and the handler tests' `fixtures.rs` use axum; `pages/` are
    `fn -> Markup` (**static-analysis** — `check-views-no-axum.sh`, which checks every other file of the
    crate's `src/`).
  - Project existence crosses as plain `String` shortcodes through `OpenWork::unknown_projects`,
    compared without regard to case; identity names no editor type for it (**structure**). An
    unknown shortcode never blocks a save: the list and edit pages warn, and on a port failure
    say the projects could not be checked (**review**; `handlers/depositors.rs` tests).
  - `route_paths()` exports the paths of `routes.rs`'s table, so the root labels every identity
    route without a second list (**structure**).
  - The depositors pages are full paths under `/editor`, built from `deposit_shell::apps`; sign-in stays at the root
    (**static-analysis** — `routes.rs`' `test_the_depositors_pages_are_under_the_editor_base_and_sign_in_stays_at_the_root`).
  - `Identity::router` returns its routes without CSRF or tracing; whoever mounts it supplies
    both (**review**).
  - Its Tailwind classes ship only through `@source '../../identity/web/**/*.rs'` in the editor's
    `style/main.css` (**review**).
  - Google's issuer is hard-coded in `GoogleOidc::google`; the issuer-taking constructor and the mock issuer are
    compiled only into the `testonly` `identity_store_test_support` target, which Bazel refuses as a dependency of
    the `deposit_server` binary (**structure**).
  - What admits a Google account is `identity_core::google::admit` alone, over claims only the adapter builds from a
    verified ID token (**static-analysis** — the `test_admit_*` tests; **review** for a second constructor of
    `GoogleClaims`).
  - The Google callback reads its query only from the `CallbackQuery` extension, never `Query<>` or the URI; without
    the middleware in front it refuses every sign-in (**static-analysis** —
    `test_callback_without_the_query_middleware_refuses_and_names_it`).
  - `Authenticated` and `Rdu` refuse a Staff-only account, and every route states its Staff expectation
    (**static-analysis** — `test_every_identity_route_refuses_a_staff_session_with_the_403_page`); `rdu` implies
    `staff` in `Groups::has` alone (**static-analysis** — `test_groups_has_rdu_always_counts_as_staff`); a right is
    asked of the group that grants it, never "not RDU" (**review**; `areas/deposit/ADR-0007`).
- **Durable state:** the SQLite file `identity.sqlite` — `users`, `user_groups`, `user_shortcodes`,
  `sessions`, `login_codes`, `mail_sends`, all `STRICT`, with five internal foreign keys, created by the
  migrations under `identity/store/src/migrations/` guarded by its own `PRAGMA user_version`; a
  merged migration is never edited, a schema change is a new one (**static-analysis** —
  `test_merged_migrations_are_never_edited` pins each merged migration's hash). **Single writer:** `identity-store`, through
  `identity-core`'s repository ports, called by `identity-web`'s handlers, the RDU bootstrap and the hourly
  sweep, the Google callback (`find_or_create_staff`, one write that finds or inserts the account and adds it to
  `staff`), and by `session::current`'s idle touch (also through `LiveAuthenticator` and `LiveBridgeAuthenticator`).
- **Fingerprint:** `d9459d0c64c8`

### areas/deposit/server

- **Paths:** `:(glob)areas/deposit/server/**`
- **Purpose:** `deposit-server`, the Deposit Area's composition root and its one binary
  (`areas/deposit/ADR-0004`): configuration loading and validation, observability, the
  security-header, CSRF, request-body-limit and OTel layers, identity's callback-query middleware applied outermost of
  the OTel layers, the untraced routes, the page-URL normalizer built from both web crates' and the VRE bridge's route paths,
  and the fallback 404. Its configuration takes Google sign-in's three `EDITOR_GOOGLE_*` settings, all or none, and
  hands the VRE bridge's `EDITOR_VRE_BRIDGE_*` settings (`EDITOR_VRE_BRIDGE_OVERRIDES` among them) over as unchecked
  text, with the history file's path (`EditorConfig::vre_bridge_history`). It
  opens identity's store, then the editor's, constructs the adapters, starts `Identity` and then
  `Editor`, builds the VRE bridge (`VreBridge`) from the `EDITOR_VRE_BRIDGE_*` settings (an inactive one
  when its build task panics), merges the three routers and the legacy `308` redirects of the editor's former root paths (`legacy.rs`,
  to the same path and query under the base, until DEV-8594 removes them), and then starts the bridge; it holds no
  business logic. Its `vre-bridge-refresh` subcommand is the
  operator's refresh. Its tests are the ones that need both capabilities, the assembled app or the binary.
- **Key entities:** `EditorConfig`, `EditorConfig::google`, `EditorConfig::vre_bridge_history`, `is_google_redirect_url` (private),
  `Secret`, `VreBridgeConfig`, `ConfigError`, `identity_settings`,
  `editor_settings`, `vre_bridge_settings`, `build_router`, `build_app`, `require_same_origin`, `normalize_page_url`,
  `MAX_REQUEST_BODY`, `TELEMETRY_NAME`, `init_otel`, `init_pyroscope`, `init_plain_logging`, `install_tracing_panic_hook`,
  `install_crypto_provider`, `extract_traceparent`, `resolve_css_href`, `not_found`, `Cli`, `Commands`, `healthcheck`,
  `vre_bridge_refresh`, `bridge_or_inactive`, `bridge_router`, `legacy::router`, `REDIRECTED_BASES`, `TestState`, `test_app`
- **Public interface:** the `deposit-server serve | healthcheck [--url <url>] | vre-bridge-refresh <SHORTCODE>` CLI
  (`healthcheck`'s `--url` defaults to `http://localhost:8080/healthz`, loopback only; `serve` exits 1 when the
  configuration or a database fails to load; `vre-bridge-refresh` exits 0, 2, 1, 75 or 64; the image's entrypoint `./deposit-server`
  with command `serve`; the image is `//areas/deposit/server:image` in its `BUILD.bazel`, built by
  `just build-docker-editor` and `.github/actions/build-editor`; an OCI image has no `HEALTHCHECK`, so
  `healthcheck` stays a subcommand); its own routes `/healthz`, `POST /telemetry/collect` and the `ServeDir`
  fallback over `areas/deposit/editor/public`. No library: nothing depends on it.
- **Local-context kit:** `areas/deposit/server/CLAUDE.md`, `areas/deposit/server/src/serve.rs`,
  `areas/deposit/server/src/router.rs`, `areas/deposit/server/src/config.rs`,
  `areas/deposit/server/src/csrf.rs`, `areas/deposit/server/tests/vre_bridge.rs`,
  `areas/deposit/server/BUILD.bazel` (at its seven-file budget; next read: `src/test_support.rs`, the assembled
  app for tests)
- **Depends on:** areas/deposit/identity (`identity-web`: `Identity`, `IdentitySettings`, `GoogleSettings`,
  `SmtpPassword`, `CODE_TTL`, `is_plausible_address`, `route_paths`, `keep_callback_query_out_of_spans`; `identity-store`:
  `Database`, `Source`, `LiveAuthenticator`, `LiveUserDirectory`, `LiveBridgeAuthenticator`,
  `LiveBridgeDirectory`), areas/deposit/editor
  (`editor-web`: `Editor`, `EditorSettings`,
  `route_paths`; `editor-store`: `Database`, `Source`,
  `LiveOpenWork`, built over the editor's store and the published set's data dir; `editor-ports` in
  tests only; data: the editor's `:public`, and `:css` in the image), areas/deposit/shell (`page`, `Home::START`,
  `not_found`: the fallback 404; `apps::EDITOR`: the legacy redirects' target), areas/deposit/vre-bridge (`vre-bridge-server`:
  `VreBridge` (`from_raw`, `inactive`, `router`, `start`, `operator_refresh`, `every_route_path`), `BridgeWeb`,
  `Inactive`, `RawSettings`, `EXIT_UNUSABLE`, `METER_SCOPE`, `HISTORY_FILE`, `panic_payload_withheld`; its tests take
  `vre_bridge_server_test_support`, over `vre-bridge-ports`' test build, and the client's test key
  `//areas/deposit/vre-bridge/client:testdata/ed25519-private.pem`; data (image only): the shipped
  inputs, `//areas/deposit/vre-bridge/inputs`),
  shared/rate-limit (`RightmostXffKeyExtractor`), shared/telemetry (`collect_route`, `is_valid_traceparent`); data (tests and image only): `//areas/access/dpe/server:corpus`, the published set (ADR-0002's one
  cross-area grant); third-party: axum, axum-tracing-opentelemetry, clap, figment, serde, thiserror,
  ureq, tokio, tower-http, tower_governor, the OpenTelemetry stack, tracing-subscriber, rustls, pyroscope,
  matchit, url; dev: jiff, reqwest, tempfile, tower, and for `vre_bridge_test` (which runs the binary)
  assert_cmd and rusqlite
- **Used by:** nothing in the workspace; the top of the Deposit Area's dependency graph, a
  separate deployable (`daschswiss/metadata-editor`), deployed as ops-deploy's `deposit` stack
  (`Service=deposit`) by `editor-docker-publish.yml` (main → stage) and
  `editor-release-publish.yml` (release → prod)
- **Boundary rules:**
  - Never depends on a capability's `core` or `api-*` crate, its `testonly` targets included; it
    mounts `identity` and `editor` through their `web` crates' facades because neither has a
    `server` crate (**structure** — `visibility` in the capability crates' `BUILD.bazel`, the root's one
    enforcer). Its tests seed and
    read through the stores' plain-value `test-support` helpers instead of `core` types.
  - Depends on no crate of another area, its `testonly` targets included (ADR-0002; **structure** — no target of the other area grants it, `//areas/access/dpe/server:corpus` being the one cross-area grant).
  - The root declares no capability route: `build_router` merges `Editor::router()`,
    `Identity::router()`, the VRE bridge's `VreBridge::router` and `legacy::router()` (redirects only, no page, no
    `fallback`, kept out of the page-URL normalizer) before the OTel layers, and `build_app` declares `/healthz` and
    `POST /telemetry/collect` after them, so both stay untraced, then wraps everything in the
    CSRF layer (**static-analysis** — `router.rs`'s tests pin the order; the login `POST`s and
    a section save in `cross_capability.rs`, every other `POST` in `csrf.rs`), and that in the
    `frame-ancestors`, `X-Frame-Options`, `nosniff` and `no-store` header layers, so CSRF
    refusals carry them too (**static-analysis** — `every_response_forbids_framing_and_sniffing`,
    `pages_are_not_stored_and_static_assets_stay_cacheable`). A new route
    is declared above the CSRF layer: one below the layers escapes both (**review**).
  - The `page.url` label is built in `page_url.rs` from `editor_web::route_paths()`,
    `identity_web::route_paths()` and `VreBridge::every_route_path()`, so a traced route cannot go unlabelled (**structure**); that
    `matchit`'s match is axum's is pinned by `every_label_is_the_route_axum_matches`
    (**static-analysis**).
  - `identity_web::keep_callback_query_out_of_spans` is the outermost layer of `build_router`, outside the OTel
    layers, so the Google callback's query never reaches the server span; a layer that reads the request URI goes
    above it (**static-analysis** — `router_google_tests.rs`: the callback's span carries neither the code nor
    `state`, and another route's `url.query` is still recorded).
  - The CSRF layer exempts no path (**static-analysis** — `csrf.rs`'s test, over the real router);
    that test's path list is kept by hand, so a new `POST` route is added to it (**review**).
  - The telemetry identity is pinned, not derived from the crate name: tracer and Pyroscope
    application name `"editor-server"` (`TELEMETRY_NAME`), Pyroscope `service.namespace=editor`,
    beacon scope `"editor"` (**review**; recorded in `CLAUDE.md`).
  - The image's `env` sets no VRE bridge output location, so a public preview's bridge does nothing
    (**review** — the comment above the `env` dict; no test reads the image's `env`, and
    `vre_bridge_test` pins only that `serve` without the variables starts the bridge inactive). The
    operator's refresh builds the bridge on a meter provider with no reader, so it exports no series
    (**static-analysis** — `vre_bridge_test` checks it connects to no OTLP endpoint).
  - The panic hook logs no payload of a panic of the VRE bridge's work (**structure** —
    `panic_payload_withheld`; **review** for a task the bridge spawns).
- **Durable state:** none of its own. It opens `identity.sqlite` and `editor.sqlite` in
  `EDITOR_DB_DIR` (two named in-memory databases when unset) and hands each store to its
  capability, which is the single writer. It hands `EDITOR_DATA_DIR` (the published set,
  read-only) to `EditorSettings` and to `LiveOpenWork`, which reads it once at construction. It computes the
  VRE bridge's history path, `<EDITOR_DB_DIR>/vre-bridge.sqlite` (`vre_bridge_history`; none when
  `EDITOR_DB_DIR` is unset), and hands it to `VreBridge::from_raw` in both `serve` and `vre-bridge-refresh`; the
  bridge opens and writes it, and the rest of the bridge's state is the bridge's (below).
- **Fingerprint:** `20bf3c6f4775`

### areas/deposit/vre-bridge

- **Paths:** `:(glob)areas/deposit/vre-bridge/**`
- **Purpose:** The Deposit Area's VRE bridge (`areas/deposit/ADR-0005`): for each allowlisted project, take
  its dump from its VRE server, turn it into an interim snapshot and the project's media files, and write them
  as a new generation into the Access Area's `sync` and `media` subtrees, behind per-project Ready tokens.
  `vre-bridge-lift` (`lift/`): the selection of the dump's `data.nq`, the public guard on it, and
  dsp-incubator's `dao-lift` `snapshot` as a library, giving the interim snapshot `lift/FORMAT.md` specifies,
  with access rights, in memory, without what the anonymous user may not view, what hangs on it and the links to it in
  formatted text (`dependents.rs`, `links.rs`), and with the count of it; or every violation of the guard or of the format's
  closed world.
  `vre-bridge-core` (`core/`): the pure logic: the settings parsed from `EDITOR_VRE_BRIDGE_*` strings, the
  allowlist and server ids, the allowlist's overrides and their rules (`Delta`, `Allowlist::apply`, `Overrides`),
  whether a refresh is forced or checks changes from T − 60 s, the shipped-input
  digest, DaTEI's file mapping (VRE resources by IRI, shipped inputs by path) resolved into stored names and IIIF
  URLs and the file manifest's bytes, and a refresh's outcome with its exit status.
  `vre-bridge-store` (`store/`): the writing side of the stand-in contract, the only code that writes the
  `sync` and `media` subtrees: a generation per refresh written whole, the Ready tokens replaced by one rename
  each, `media` before `sync`, the rollback of a failed `sync` rename, the replacement record (`.replaced`)
  that keeps a replaced generation for an hour, recovery, removal of unlisted projects,
  the lock, the nightly-run and start records and the empty records of projects with nothing public (`empty.rs`), the sweep of leftover dump directories, a path's free space
  (`statvfs`), and the history (`history`: the SQLite file `vre-bridge.sqlite`, its events for 30 days and per project
  the count of what is left out, one writer thread per process fed by a channel).
  `vre-bridge-client` (`client/`): DSP-API with the service identity: Ed25519 service tokens, the project
  lookup, the change check, the export lifecycle, the dump's download and its unpacking into a private
  `0700` directory (`data.nq` and the ontologies only, both within a size cap), anonymous file downloads
  (only below the server's configured base and IIIF base, no redirect followed, within a size cap).
  `vre-bridge-ports` (`ports/`): what the bridge asks of identity, `std` only: who is asking (`Principal`,
  `Authenticator`), the names behind account ids (`Directory`), and the bridge's rights mapped from groups, one
  function each (`may_see_bridge`, `may_refresh`, `may_override`), all held by `staff`, and whether the
  bridge's header links to the editor (`has_editor_access`, not a right).
  `vre-bridge-web` (`web/`): the bridge's pages as `fn -> Markup` over `deposit-shell`'s `bridge_page`: the
  status page (an active bridge's state with the storage bar, its projects table and the line per project pending removal, or the
  inactive page with the variable at fault), the history page, the Overrides page, its confirmation and the
  drift banner, the 403 and 404, and the bridge's navigation, built from `mosaic-tiles` (alert, button, link,
  table, select, text_field, a read-only textarea, `labelled_copy_button`); no handler, no axum.
  `vre-bridge-server` (`server/`): the `VreBridge` facade `deposit-server` builds from its configuration
  and starts (inactive, with a named reason, when unconfigured or misconfigured); the bridge's routes
  (`GET /vre-bridge`, `GET /vre-bridge/history`, `POST /vre-bridge/projects/{shortcode}/refresh`, and with
  `EDITOR_VRE_BRIDGE_OVERRIDES` on `GET`/`POST /vre-bridge/overrides` and `GET /vre-bridge/overrides/confirm`) behind
  `VreBridge::router`, their `Staff` extractor over `vre-bridge-ports` (no session:
  the sign-in redirect; outside `staff`: the 403 in the bridge's header, logged by account id and groups); start-time sweep and
  recovery under the lock; the expiry pass, a recovery every minute under the lock when it is free
  (`expiry.rs`); the schedule of the nightly run in its time zone; the nightly run (record, sweep,
  recovery, removal, then each project, a busy one retried; on a Sunday an export of each, written only if it
  differs from what is online); the refresh at start of the projects whose tokens, or empty record, do
  not match the bridge (`start_refresh.rs`), beside the schedule; the operator's refresh with its exit status; a member's
  refresh from the page (`page_refresh.rs`), in a background task under the same lock; and
  one refresh of a project (`Refresher`), from recovery and the change check through the export, the lift,
  a DaTEI project's mapped files (their file values read from `data.nq` for the resources the snapshot
  holds, the texts downloaded anonymously) and both subtrees' new generation to the outcome's report, over the `Vre`, `Report` and `Clock` traits; the
  outcome line and the metrics (meter scope `vre_bridge`); the free space of `sync`, `media` and the work
  directory, sampled every 60 s into memory for the location gauges and the page; which panics' payloads a panic hook withholds.
- **Key entities:** `lift`, `Lifted`, `LeftOut`, `Snapshot`, `Stats`, `LiftError`, `Violation`, `Problem`, `SubjectKind`,
  `ViolationReport`, `Kind`, `Handling`, `ValueKind`, `INTERIM_FORMAT_VERSION`, `TRANSFORMATION_VERSION`; internal:
  `Dump`, `Read`, `Index`, `Ontology`, `Selection`, `Rights`, `Violations`, `Rule` (`vre-bridge-lift`);
  `RawSettings`, `SigningKeyFiles`, `Settings`, `ServerSettings`, `SettingsError`, `EntryRef`,
  `ServerId`, `Allowlist`, `AllowlistEntry`, `Running`, `Demand`, `RefreshReason`, `Decision`, `EmptyRecord`, `DigestError`, `Outcome`,
  `RefusalReason`, `FailureReason`, `FileMapping`, `MappingEntry`, `Source`, `MappingError`, `FileValue`, `FilePlan`,
  `ManifestEntry`, `Target`, `Download`, `FileRefusal`, `Delta`, `Overrides`, `Refusal` (`vre-bridge-core`); `Principal`, `Group`, `Groups`,
  `Authenticator`, `Directory`, `PortFuture`, `Unavailable`, `may_see_bridge`, `may_refresh`, `may_override`,
  `has_editor_access`,
  `FakeAuthenticator`, `FakeDirectory` (`vre-bridge-ports`);
  `Subtrees`, `Subtree`, `GenerationWriter`, `Sizes`, `TokenState`, `TokenStatus`, `Broken`, `Lock`, `EmptyRecords`, `RecoveryReport`,
  `RemovalReport`, `StoreError`, `Space`, `History`, `HistoryError`, `Event`, `EventKey`, `Trigger`, `OverrideDetail`,
  `Online`, `OnlineSizes`, `RETENTION` (`vre-bridge-store`); `ServiceIdentity`, `Server`, `Timeouts`, `ExportTrigger`,
  `ExportStatus`, `DeleteOutcome`, `Changes`, `DumpZip`, `DumpDir`, `ClientError`, `FileError`
  (`vre-bridge-client`); `VreBridge`, `Inactive`, `Refresher`, `Busy`, `Vre`, `Report`, `LogReport`,
  `RefreshReport`, `RefreshSizes`, `Clock`, `SystemClock`, `BridgeWeb`; internal: `Active`, `OtelReport`, `ProjectLedger`,
  `Activity`, `Spaces`, `Location`, `Files`, `Staff`, `HistoryState`, `HistoryReport`, `PageRefresh` (`vre-bridge-server`);
  `Frame`, `Status`, `ProjectRow`, `Storage`, `Listing`, `Entry`, `What` (`vre-bridge-web`)
- **Public interface:** the `vre_bridge_lift` library: `lift(dump_dir) -> Result<Lifted, LiftError>`,
  `Lifted { snapshot, stats, files, left_out }`, `LeftOut { resources, values }`, `SelectedFiles::of`, `SelectedFile`, `Snapshot::{write_to, reader}`, `Stats` and the key types of its counts,
  `LiftError::{Dump, Refused, NothingPublic, ClosedWorld, Internal}`, `ViolationReport::counts`, the two version constants.
  The `vre_bridge_core`
  library: `Settings::parse(RawSettings) -> Result<Option<Settings>, SettingsError>` (`None`: no output
  location, the bridge does nothing), `Allowlist::entries`, `ServerId::parse`,
  `Settings::check_iiif_bases`, `inputs_digest(dir) -> Result<String, DigestError>`, `shipped_names`,
  `RESERVED_NAMES`, `Running::new`, `decide(sync, media, empty, entry, running, demand) -> Decision`, `EmptyRecord::{parse, to_text}`,
  `Outcome::{exit_code, as_str, reason}`, `FileMapping::{parse, entries, iris}`, `plan_files`, `manifest_bytes`,
  `FILE_MAPPING`, `Delta`, `Overrides`, `Allowlist::apply`, `Refusal`.
  The `vre_bridge_store` library: `new_generation_name`, `Subtrees::{new, root, begin, read_tokens, recover, recover_project,
  withdraw, remove_unlisted, tokenless_projects, token_status, pending_removal, holds_output}`, `history::History::{open, append, end, prune, page}`,
  `RETENTION`, `Online`, `GenerationWriter::{generation, write, write_from, copy_tree, copy_file,
  write_rights_record, sizes, commit, abort}`, `Lock::{try_acquire, nightly_done_on, record_nightly,
  starts_cut_short, record_start, clear_starts}`, `EmptyRecords::{beside, read, write, delete, delete_unlisted}`, `sweep_work_dir`, `is_swept`,
  `free_space`, `Space`, `RIGHTS_RECORD`, `Result`; synchronous file-system calls. The `vre_bridge_client` library:
  `ServiceIdentity::{new, token}`; `Server::{new, with_file_base, project_iri, changes, export, export_status,
  wait_completed, wait_finished, download, delete_export, download_file}` (`download` and `download_file` with
  a byte cap); `private_work_dir`,
  `unpack` (with a byte cap), `DUMP_DIR_PREFIX`. The `vre_bridge_ports` library: `Principal`, `Group`, `Groups`,
  `Authenticator`, `Directory`, `PortFuture`, `Unavailable`, `may_see_bridge`, `may_refresh`, `may_override`;
  `FakeAuthenticator` and `FakeDirectory` behind `test-support`. The
  `vre_bridge_server` library: `VreBridge::{from_raw, start, operator_refresh, is_active, inactive_reason}`
  (`from_raw(RawSettings, &Meter, Option<PathBuf>) -> VreBridge`, the last the history file or none;
  `start(&self)` returns at once and never panics;
  `operator_refresh(&self, shortcode) -> ExitCode`), `Inactive`, `EXIT_UNUSABLE` (64), `EXIT_LOCKED` (75), the
  re-exported `RawSettings`, `SigningKeyFiles`, `Online`, `OnlineSizes`, `Trigger`, `EventKey` and `HISTORY_FILE`, `panic_payload_withheld`,
  `METER_SCOPE`; the instruments
  `vre_bridge.refresh.outcomes`, `vre_bridge.active`, the project gauges `vre_bridge.project.*` and the
  location gauges `vre_bridge.location.free` and `.size` on the meter `from_raw` is given; `Refresher::{new, refresh}`
  (`new(vre, report, subtrees, settings, clock)`, `refresh(&Lock, &AllowlistEntry,
  Demand, Trigger, Option<EventKey>) -> Result<Outcome, Busy>`), the `Vre` trait (implemented for `BTreeMap<ServerId, Server>`), `Report` with
  `LogReport`, `Clock` with `SystemClock`, `sweep_dump_dirs`; `VreBridge::{router, route_paths,
  every_route_path, inactive}` with `BridgeWeb { authenticator, directory, css_href, traceparent }`, and the routes
  `GET /vre-bridge`, `GET /vre-bridge/history`,
  `POST /vre-bridge/projects/{shortcode}/refresh` and the override routes (`has_editor_access`, `may_refresh`,
  `may_override` in `vre-bridge-ports`). The `vre_bridge_web` library, to `vre-bridge-server` alone:
  `status::{page, Status}`, `history::{page, Listing, Entry, What::phrase}`, `overrides::{page, confirm, Page, Drift,
  Confirmation}` (the drift banner `overrides::banner` is crate-private), `forbidden`, `not_found`, `Frame`,
  `refresh_href`, `HISTORY_HREF`, `OVERRIDES_HREF`, `CONFIRM_HREF`, `NAV` and `NAV_WITH_OVERRIDES`.
  No binary.
- **Local-context kit:** `areas/deposit/vre-bridge/CLAUDE.md` (the crate table, the page, the history, the
  overrides, the nightly run, the refresh at start), `areas/deposit/vre-bridge/CONTEXT.md`, `areas/deposit/vre-bridge/lift/FORMAT.md`,
  `areas/deposit/vre-bridge/server/src/lib.rs` (the blocking rule, the three traits),
  `areas/deposit/vre-bridge/server/src/refresh.rs` (one refresh, step by step),
  `areas/deposit/vre-bridge/server/src/web.rs` (the routes and the `Staff` extractor),
  `areas/deposit/vre-bridge/web/src/lib.rs`. Next reads, by task: the lift (`lift/src/lib.rs`, `lift/src/guard.rs`,
  `lift/src/snapshot/mod.rs`), the settings and decisions (`core/src/lib.rs`, `core/src/datei.rs`,
  `core/src/overrides.rs`), the subtrees and history (`store/src/lib.rs`, `store/src/history/mod.rs`,
  `shared/stand-in/src/lib.rs`), DSP-API (`client/src/lib.rs`), the rights (`ports/src/lib.rs`), the runs and
  metrics (`server/src/nightly.rs`, `server/src/page_refresh.rs`, `server/src/history.rs`, `server/src/report.rs`,
  `server/src/space.rs`). The kit was 16 files and is cut to seven: the bridge's own `CLAUDE.md` carries the map
  between them.
- **Depends on:** shared/names (`vre-bridge-core`, `vre-bridge-store`, `vre-bridge-server`), shared/instant (`vre-bridge-client`,
  `vre-bridge-store`, `vre-bridge-server`), shared/stand-in (`vre-bridge-core`,
  `vre-bridge-store`, `vre-bridge-server`), areas/deposit/shell (`vre-bridge-web`, `vre-bridge-server`), modules/mosaic
  (`vre-bridge-web`); third-party: oxigraph
  (no default features), oxsdatatypes, quick-xml and thiserror (`vre-bridge-lift`); jiff, serde, serde_json, sha2, thiserror (`vre-bridge-core`, which
  also takes the two version constants from `vre-bridge-lift`); jiff, rand, rusqlite (the history), rustix (`fs`),
  thiserror, tracing (`vre-bridge-store`); `tempfile` in tests only; reqwest, jsonwebtoken, zip (reading only), tempfile, tokio,
  serde, serde_json, url, percent-encoding, jiff, uuid, thiserror, tracing and rustls, for the provider check
  (`vre-bridge-client`; base64 in tests only); maud (`vre-bridge-web`); the other six
  bridge crates, async-trait, axum, jiff, maud, opentelemetry, tempfile, tokio
  and tracing (`vre-bridge-server`; in tests only `opentelemetry_sdk`, tower, rustls, serde_json, tracing-subscriber,
  wiremock and zip)
- **Used by:** areas/deposit/server (`vre-bridge-server`, which grants `deposit-server` alone;
  the `inputs` filegroup, for its image; in tests `vre_bridge_server_test_support` and the client's test key
  `client/testdata/ed25519-private.pem`), areas/deposit/identity (`identity-store` implements `vre-bridge-ports`),
  areas/deposit/editor (its stylesheet scans `vre-bridge-web`'s `tailwind_sources`; the editor's header links
  `/vre-bridge` by URL only); areas/access/datei for data only (`datei-store-build`'s Keller configuration test
  reads the exported `inputs/083C/datei.toml`, which is regenerated whenever DaTEI's configuration format changes,
  or that test fails). `vre-bridge-lift` grants `vre-bridge-core`, which takes its
  version constants, and `vre-bridge-server`. `vre-bridge-core`, `vre-bridge-store` and `vre-bridge-client`
  each grant `vre-bridge-server` alone, and so does `vre-bridge-web`
- **Boundary rules:**
  - `vre-bridge-core` uses no web framework, Maud or database crate (**static-analysis** —
    `check-capability-deps.sh`, the `core` role), and only `vre-bridge-server` links it (**structure** —
    `visibility`). It has no network code and reads no file but the shipped inputs it digests and lists (**review**).
  - No `SettingsError`, and no `Debug` of `RawSettings` or `Settings`, holds a signing key; an entry of
    `EDITOR_VRE_BRIDGE_SIGNING_KEY_FILES` is named by its position only, so a key pasted where its path belongs is
    not quoted (**static-analysis** — `vre-bridge-core`'s tests; **review** for new variants).
  - `vre-bridge-ports` depends on `std` alone (**structure** for first-party crates, its `BUILD.bazel` has no
    `deps`; **static-analysis** for third-party crates, `check-capability-deps.sh`, the `ports` role). It grants
    `identity-store` and `vre-bridge-server` alone (**structure** — `visibility`).
  - `vre-bridge-web` holds views only: no web framework, no database crate (**static-analysis** —
    `check-capability-deps.sh`, the `web` role beside a `server` crate), and only `vre-bridge-server` links it
    (**structure** — `visibility`).
  - Every bridge route takes the `Staff` extractor and has an expectation for each account kind
    (**static-analysis** — `web_tests.rs`' `test_every_route_answers_each_account_kind` over its `ROUTES`, which a
    new route joins); every `NAV` and `NAV_WITH_OVERRIDES` href is a route of the bridge that shows it
    (**static-analysis** — `test_every_nav_href_is_a_route`). Every route is a full path under `/vre-bridge`, built
    from `deposit_shell::apps` (`bridge_path!`, `VRE_BRIDGE`) (**static-analysis** —
    `test_every_route_path_lies_under_the_bridges_base`). The override routes exist only with
    `EDITOR_VRE_BRIDGE_OVERRIDES` on, and overrides live in memory only, lost at restart; the operator's refresh
    reads the environment's allowlist and no override (**review**).
  - A bridge right is asked through its function in `vre-bridge-ports`, never by testing a group ad hoc
    (**review**; what each function grants is pinned by its table test over every group combination).
  - `vre-bridge-lift` uses no web framework, Maud, database crate, HTTP client or `tokio` (**static-analysis** —
    `check-capability-deps.sh`, the `lift` role).
  - Only the bridge's own crates link `vre-bridge-lift` (**structure** — `visibility`).
  - `vre-bridge-client` uses no web framework, Maud or database crate (**static-analysis** —
    `check-capability-deps.sh`, the `client` role), and only `vre-bridge-server` links it (**structure** —
    `visibility`).
  - A dump is downloaded and unpacked only into the private `0700` work directory (**structure** — `download`
    and `unpack` take a `TempDir`; **review** that it is `private_work_dir`'s), never `admin.nq` or `permission.nq`, and a zip entry with an absolute
    path, `..` or a symlink fails it before anything is written (**static-analysis** —
    `vre-bridge-client`'s tests).
  - No `ClientError` holds a token, a key, a URL or a response body, and the `Debug` of `ServiceIdentity` and
    `Server` holds no key or token; `Server` shows its base URL, which `Server::new` refuses with credentials
    (**static-analysis** — `vre-bridge-client`'s tests; **review** for new variants).
  - `lift/FORMAT.md` is normative and this repository's copy is authoritative; its section numbering, its §4
    table and its §15 vocabulary match the code (**static-analysis** — `format_doc_tests.rs`).
  - The lift's production code calls no `expect`, `unwrap`, `panic!` or `unreachable!` (**static-analysis** —
    the four clippy lints denied outside tests).
  - Only `vre-bridge-server` links `vre-bridge-store` (**structure** — `visibility`).
  - Only `vre-bridge-store` writes the subtrees (**review**).
  - A token names only a generation written whole and flushed, and is replaced by one rename within the
    project's directory, `media` before `sync`; nothing else is assumed atomic, and no symlink is created
    (**static-analysis** — the store's tests; **review** for NFS).
  - The store writes only below `<root>/<shortcode>/`, the lock file and its record, and the history's
    `vre-bridge.sqlite` with its `-wal` and `-shm` siblings, and deletes below a shortcode not on the allowlist
    only by removal (**static-analysis** — the confinement and removal tests).
  - A refused or failed refresh leaves the project's tokens as they were, deletes its export and leaves the
    work directory empty; its logs hold no literal of the dump, no key and no token (**static-analysis** —
    `vre-bridge-server`'s tests).
  - A refresh runs every store call, the unpacking, the lift, the digest and the work directory's removal in
    `spawn_blocking` (**review**).
  - Metric attributes take their values from the allowlist, a subtree's shortcode directories or a fixed set
    (**review**; `report_tests.rs` pins the attributes).
  - The history's schema changes only by a new forward-only migration under `store/src/history/migrations/`
    (**static-analysis** — `history/tests.rs`' `test_merged_migrations_are_never_edited`); its rows never carry an
    address (**review**), and `shown_history::what` reads every row kind and outcome the schema's `CHECK` lists admit
    (**static-analysis** — a test holds the two equal).
  - Every task `vre-bridge-server` spawns goes through `withhold.rs`' `spawn` or `spawn_blocking`, which withhold its
    panics' payloads (**static-analysis** — clippy's `disallowed_methods` and `disallowed_types` over `bazel/clippy.toml`, denied in the
    crate outside tests); a page refresh runs in a task that is never aborted (**review**).
- **Durable state:** the `sync` and `media` subtrees, of which `vre-bridge-store` is the single writer
  (`GenerationWriter`, `Subtrees::{recover, remove_unlisted}`; called by the nightly run, the refresh at start,
  the operator's refresh and the page refresh, always under the lock, so one at a time), the lock file with its nightly-run record
  (`Lock::record_nightly`, the nightly run alone) and its start record (`Lock::record_start`, the refresh at start
  alone), and the history, `<EDITOR_DB_DIR>/vre-bridge.sqlite` (none when
  `EDITOR_DB_DIR` is unset; 30 days, pruned at start and by each nightly run). The history has **two writer
  processes**, `deposit-server serve` and the operator's `vre-bridge-refresh`, each through one writer thread in
  `vre-bridge-store` (`vre-bridge-history`, fed by a channel), every write in `BEGIN IMMEDIATE` on a WAL file: a
  recorded exception to the single-writer rule, the same code in both. The start-time sweep assumes one
  `deposit-server` per history file (**review**). The overrides are in memory only. The lift and core hold nothing
  between calls; the private work directory of a refresh in progress is created and removed by the server through
  the client's `private_work_dir`.
- **Fingerprint:** `ad4d8cb659c9`

### modules/mosaic

- **Paths:** `:(glob)modules/mosaic/**`
- **Purpose:** Mosaic, the DaSCH design system: `mosaic-tiles`, a library of Maud component
  functions and builders with co-located CSS and the design tokens, and `mosaic-playground`,
  a plain Axum showcase binary. Shared kernel of every hypermedia server here; other DaSCH
  codebases adopt it by copy, never by dependency, so nothing outside this repository can
  break when a tile changes.
- **Key entities:** `ComponentBuilder`; constructors `badge`, `button`, `alert`, `card`, `link`,
  `table`, `tabs`, `text_field`, `select`, `textarea` (its `TextareaBuilder` has `.readonly()`, never `disabled`,
  and `.label_hidden()`), `checkbox_group`, `radio_group` (its
  `RadioGroupBuilder` has `.segmented()` for a decision-like choice and `.legend_hidden()`),
  `repeatable_list`, `icon`, `copy_button` and `labelled_copy_button` (an outline button showing the word "Copy",
  which also shows the outcome), `loading`, `breadcrumb`, `combobox` (with `combobox_results`,
  `combobox_listbox`, `combobox_groups`, `combobox_option`, `combobox_status`); builders
  `BadgeBuilder`, `ButtonBuilder`, `TextFieldBuilder`, …; variant enums with `css_class()`
  (`ButtonVariant`, whose `Danger` is a destructive confirmation's own button, `ButtonSize`, `BadgeVariant`,
  `BadgeSize`, `CardVariant`, `AlertVariant`, `InputType`); `IconData`;
  playground `router`, `COMPONENT_NAV`
- **Public interface:** the `mosaic-tiles` crate (`ComponentBuilder`, `components::*`);
  two CSS files consumers `@import` — `tiles/src/components/theme_provider/tokens.css` and
  `tiles/src/components/components.css` (the barrel); the tiles `.rs` sources as a Tailwind
  `@source` glob (`//modules/mosaic/tiles:tailwind_sources`, with `:stylesheets` for the CSS files, both
  visible to the DPE, editor and playground packages); the playground binary and its image
  `//modules/mosaic/playground:image` (stylesheet `//modules/mosaic/playground:css`).
- **Local-context kit:** `docs/src/mosaic/component-api-conventions.md`,
  `modules/mosaic/CLAUDE.md`, `modules/mosaic/tiles/src/builder.rs`,
  `modules/mosaic/tiles/src/components/badge/mod.rs`,
  `modules/mosaic/tiles/src/components/mod.rs`,
  `modules/mosaic/tiles/src/components/components.css`, `modules/mosaic/playground/src/app.rs`
- **Depends on:** nothing in the workspace; third-party: maud, icondata (tiles); axum, tokio,
  tower-http, optional tower-livereload + notify behind `dev` (playground)
- **Used by:** areas/access/dpe (`dpe-web`, `dpe-server`), areas/deposit/editor (`editor-web`),
  areas/deposit/shell (`deposit-shell`), areas/deposit/identity (`identity-web`), areas/deposit/vre-bridge
  (`vre-bridge-web`: alert, button, link, table, select, text_field, textarea, `labelled_copy_button`); all three
  Tailwind entries (`areas/access/dpe/style/main.css`, `areas/deposit/editor/style/main.css`,
  `modules/mosaic/playground/style/main.css`)
- **Boundary rules:**
  - Depends on no `shared-*` or service crate (**structure** — `mosaic_tiles` lists only `icondata` and `maud` in `deps`, and no `shared-*` or service target grants it). The `combobox` tile takes the caller's Datastar
    search expression as an opaque string, so Mosaic stays free of `shared-datastar` (**structure**).
  - Every `css_class()` returns a complete literal class string so Tailwind's scan sees it;
    stated in six places, enforced by nothing — a violation surfaces as unstyled markup at
    runtime (**docs-only**; candidate for promotion).
  - `Warning` variants only where the reader must act; a normal state uses `Info` or a
    `Secondary` badge (**docs-only** — `modules/mosaic/CLAUDE.md` and the variant enums' docs).
  - Accessibility is the tile's responsibility, not the caller's; the working a11y gate is the
    editor's axe-core suite, which `a11y-editor.yml` triggers on `modules/mosaic/**`
    (**static-analysis**, indirectly).
  - Consumers use tiles through the crate API; DPE's and the editor's markup still hardcodes Mosaic
    class strings in places (`card card-bordered`, `btn btn-outline`, `field-label`, and `tooltip`,
    which has no tile at all) — a reach-in, recorded (**review**). List them with
    `grep -rnE --include='*.rs' '"[^"]*\b(card card-bordered|btn btn-[a-z]+|field-label|tooltip)\b[^"]*"' areas shared`.
  - A tile is declared in `tiles/src/components/mod.rs`, a form input in
    `tiles/src/components/form/mod.rs`; `lib.rs` re-exports the module with one glob and is never
    edited (**docs-only** — `modules/mosaic/CLAUDE.md` and the
    `add-mosaic-component` skill).
- **Durable state:** none. The playground E2E suite is dormant (no recipe, no CI job runs it).
- **Fingerprint:** `fa3eb28ea0e5`

### shared/fair

- **Paths:** `:(glob)shared/fair/**`
- **Purpose:** `shared-fair` — the FAIR exposure engine: one resolved graph per published
  object, and one writer per representation reading it. `ProjectGraph::build` applies agent
  resolution, placeholder filtering, multilingual preference and temporal-coverage resolution
  once; `RecordGraph::build` infers a record's creators from the record alone and needs no
  context. The mandatory-creator fallback is resolved once too, but as a derived accessor
  (`creators_with_fallback()` on each graph) rather than in `build`: only the representations
  DataCite's mandatory-creator rule governs apply it, and Dublin Core deliberately does not,
  because `oai_dc` names no creator an object does not have. Every representation then reads the
  same facts, so no two can disagree about one object (ADR-0005). Holds the DataCite and Dublin Core mappings that used to live in
  `dpe-api-oai`; the OAI-PMH envelope, verbs, identifiers and set specs stayed there.
- **Key entities:** `ProjectGraph`, `RecordGraph`, `PartRef`, `ResolveContext`, `AgentKind`,
  `ProjectAgent`, `RecordCreator`, `LicenseRef`, `TemporalRef`, `DisciplineRef`, `SpatialRef`,
  `FundingRef`, `PublicationRef`, `resolve_agent`, `UrlLayout`, `Candidate`, `Link`, `LinkSet`,
  the writers `project_to_datacite`, `project_to_dublin_core`, `record_to_datacite`,
  `record_to_dublin_core`, `project_to_dublin_core_meta`, `project_to_schema_org` and
  `project_to_link_set`, the embedding helper `script_safe_json`, and the output models
  `DataCiteRecord` and `DublinCoreRecord`
- **Public interface:** the root re-exports in `src/lib.rs` (the graphs and their refs, the
  seven writers — each named `{subject}_to_{format}` — the DataCite and Dublin Core models)
  plus the module paths `graph::*`,
  `project_graph::*`, `datacite::*`, `dublin_core::*`, `dublin_core_meta::*`,
  `record_datacite::*`, `record_dublin_core::*`, `schema_org::*`, `signposting::*`,
  `resolve::{resolve_agent, ResolvedAgent}` and the vocabulary helpers
  in `helpers::*`. `ResolveContext::new(lookup, periods, enriched)` is the wiring point: a
  consumer adapts its own store behind `shared_metadata::ContributorLookup` and the two
  temporal tables.
- **Local-context kit:** `shared/fair/src/lib.rs`, `shared/fair/src/graph.rs`,
  `shared/fair/src/project_graph.rs`, `areas/access/dpe/api-oai/src/metadata/mod.rs` (the OAI call
  site), `areas/access/dpe/api-oai/src/metadata/corpus.rs` (the corpus-wide tests),
  `shared/README.md`, `docs/adr/0005-fair-landing-pages-in-the-access-area.md`. The kit is at
  its seven-file budget, so the second call site, `areas/access/dpe/server/src/metadata.rs`, is named
  here rather than added: it is where the landing page's writers are called and the `UrlLayout`
  is built.
- **Depends on:** shared/metadata, and `serde_json` at runtime (the JSON-LD writer's `Value` is
  its output type, and `script_safe_json` serialises it); nothing else in the workspace. No
  other third-party runtime dependency.
- **Used by:** areas/access/dpe — `dpe-api-oai` (the OAI writers) and `dpe-server` (the landing
  page's JSON-LD, meta tags and Signposting links). `dpe-core` does not and must not: the domain
  crate never depends on the exposure engine. ADR-0005 names the consumers still to come: DPE's
  record pages, CPE, and the Deposit Area's FAIR assessment.
- **Boundary rules:**
  - Depends on no service crate (**structure** — its `deps` hold no service target, and no service target grants it); holds no path into a service
    module (**static-analysis** — `.github/scripts/check-shared-paths.sh`, run by `just check`).
  - No web framework, no Maud, no routes: a writer returns a `String` or a
    `serde_json::Value`, and the consuming service turns that into a response (**review**).
  - Only `ProjectGraph::build`, `RecordGraph::build` and `PartRef::from_record` take a
    wire-contract root aggregate (`&ProjectRaw`, `&Record`); a builder's own private helpers may
    take one to decompose construction, and no public writer takes anything but a graph or a
    graph-derived field. Resolution happens once, at the build call, and a writer cannot reach
    past the graph to re-derive a fact (**review**).
  - Corpus-wide tests over the committed data live in the consumer that owns the data
    (`areas/access/dpe/api-oai/src/metadata/corpus.rs`), not here (**review**).
- **Durable state:** none. Holds no cache and reads no environment; the contributor lookup and
  the two temporal tables arrive in `ResolveContext`.
- **Fingerprint:** `9091fa2cfb6b`

### shared/metadata

- **Paths:** `:(glob)shared/metadata/**`
- **Purpose:** `shared-metadata` — the research-metadata wire contract and the rules for
  reading a value out of it: `ProjectRaw` and its parts, `Person`, `Organization`, `Record`,
  `Multilingual`, the placeholder rule, shortcode validation, the link and DOI character rules
  (bare-DOI recognition and its `https://doi.org/` resolution), the record-ARK rules (host
  normalisation, dropping a versioned ARK's timestamp), temporal-coverage resolution,
  and the per-project checks. The published language between the Deposit and Access Areas.
- **Key entities:** `ProjectRaw`, `Multilingual`, `is_placeholder`, `multilingual_value`,
  `is_valid_shortcode`, `is_bare_doi`, `breaks_an_address`, `pid_href`,
  `DATA_MANAGEMENT_PLAN_NOT_ACCESSIBLE`, `AuthorityFileReference`, `Person`, `Organization`, `Record`,
  `RecordPid`, `RecordFile`, `ARK_PATH_PREFIX`, `with_ark_host`, `strip_ark_timestamp` (a record id
  without its ARK version timestamp, for readers whose output is the same at every version),
  `Finding`, `ContributorRef`, `ContributorLookup`, `is_organization_id`,
  `check_project`, `contributor_refs`,
  `completeness_gap`, `resolve_in`, `chronontology::load_from`, `temporal_enrichment::load_from`
- **Public interface:** the root re-exports in `src/lib.rs` plus the module-path items
  `temporal_coverage::*`, `w3cdtf::*`, `chronontology::*`, `temporal_enrichment::*`,
  `utils::parse_url_value` (the `url` reading rule, not re-exported at the root),
  `project::{CONTRIBUTOR_ROLES, ROLES_NOT_OFFERED, PROJECT_STATUS_VALUES, TYPE_OF_DATA_VALUES}`;
  the fixture `testdata/0803-records.json`, exported to `dpe-api-oai` alone (`exports_files`) and read by its tests — the
  single copy of the sample (`testdata/0862-records.json` is read by the crate's own tests only).
- **Local-context kit:** `shared/metadata/src/project.rs`,
  `shared/metadata/src/lib.rs`, `shared/README.md`,
  `areas/deposit/editor/core/src/form/registry.rs`, `areas/deposit/editor/core/src/draft.rs`,
  `areas/access/dpe/core/src/project.rs`, `areas/deposit/editor/core/tests/canonical_round_trip.rs`
  (a contract member moves with all four consumer files in one commit; the editor's `pull-requests`
  crate reads the contract too)
- **Depends on:** nothing in the workspace; third-party: serde, serde_json (`preserve_order`,
  which the editor's canonical writer requires), tracing
- **Used by:** areas/access/dpe (all four crates), areas/deposit/editor (`editor-core`, `editor-web`, `editor-pull-requests`),
  areas/deposit/identity (`identity-web`), shared/fair,
  the DPE fuzz targets (`//areas/access/dpe/server/fuzz`).
  Not areas/access/server, no CPE crate and not `sync-store`
- **Boundary rules:**
  - Depends on no service crate (**structure** — its `deps` hold no service target, and no service target grants it); holds no path into a service
    module (**static-analysis** — `.github/scripts/check-shared-paths.sh`, run by `just check`).
  - Reads no environment: both lookup tables load from a caller-supplied `data_dir`; the caches
    live in `dpe-core`, and `dpe-server`'s validation, `editor-web` (`startup.rs`) and
    `editor-pull-requests` load their own (**review**).
  - Member order in `ProjectRaw` **is** the on-disk order of every committed project file
    (**static-analysis** — `every_committed_project_file_round_trips_byte_identically`).
  - Tests that read committed data live in the consumer that owns the data, not here
    (**review**).
  - `breaks_an_address` is the one hidden-character predicate for every formatted value
    (`editor-core`'s `form::format`), and `pid_href` the one bare-DOI resolver for every surface
    that links a publication pid (`dpe-web`, `shared/fair`'s `ProjectGraph`); a new case is
    added here, not in a consumer (**review**).
- **Durable state:** none. Loads `chronontology-periods.json` and
  `temporal-coverage-enrichment.json` from whatever directory it is given.
- **Fingerprint:** `14d825167a9e`

### shared/instant

- **Paths:** `:(glob)shared/instant/**`
- **Purpose:** `shared-instant` — the one text an instant (`jiff::Timestamp`) is written as in JSON, SQLite columns
  and files: UTC with three fractional digits, so that text order is time order.
- **Key entities:** `utc_millis`, `json`
- **Public interface:** `utc_millis`, and the module `json` for `#[serde(with = "shared_instant::json")]`
- **Local-context kit:** `shared/instant/src/lib.rs`, `shared/README.md`, `areas/deposit/identity/store/src/mapping.rs`
- **Depends on:** third-party `jiff` and `serde`
- **Used by:** areas/deposit/editor (`editor-core`, `editor-store`, `editor-web`), areas/deposit/identity
  (`identity-store`), areas/deposit/vre-bridge (`vre-bridge-client`, `vre-bridge-store`, `vre-bridge-server`)
- **Boundary rules:**
  - Depends on no service crate; holds no path into one (**structure** + **static-analysis**,
    as for `shared-metadata`).
  - An instant reaches the editor's and identity's SQLite columns through `utc_millis` (**structure**: jiff has no
    rusqlite conversion here).
- **Durable state:** none.
- **Fingerprint:** `090f50a6d90c`

### shared/names

- **Paths:** `:(glob)shared/names/**`
- **Purpose:** `shared-names` — the name rules every reader and writer of a project's stand-in data
  applies to a caller's string before it reaches storage: a shortcode is four upper-case hex digits
  (stricter than `shared-metadata`'s `is_valid_shortcode`, so `0801a`–`0801e` are refused), a file name
  is `/`-separated segments of `[A-Za-z0-9._-]`, none empty or starting with `.`, so no name climbs
  out of a project's subtree by its spelling. A permanent crate: the rules outlive the stand-ins
  (ADR-0002), and it is part of the closure CPE's crates are copied with (ADR-0007).
- **Key entities:** `is_shortcode`, `is_file_name`
- **Public interface:** `is_shortcode(&str) -> bool`, `is_file_name(&str) -> bool`; `cpe-ports`
  re-exports both, so CPE's callers name them `cpe_ports::is_shortcode`.
- **Local-context kit:** `shared/names/src/lib.rs`, `shared/README.md`,
  `areas/access/cpe/ports/src/lib.rs` (the bytes port's use of the rules),
  `areas/access/media/store/src/lib.rs` (a file-system reader that also refuses symlinks)
- **Depends on:** nothing
- **Used by:** areas/access/cpe (`cpe-ports`, re-exported), areas/access/datei (`datei-ports`), areas/access/media (`media-store`),
  areas/access/sync (`sync-store`), shared/stand-in, areas/deposit/vre-bridge (`vre-bridge-store`,
  `vre-bridge-core`, `vre-bridge-server`)
- **Boundary rules:**
  - Depends on no service crate; holds no path into one (**structure** + **static-analysis**,
    as for `shared-metadata`).
  - One definition of each rule: a crate that reads or writes stand-in data by a caller's shortcode
    or file name applies these, never a copy (**review**). The rule cannot see a symbolic link; a
    file-system reader refuses those itself (**review**).
- **Durable state:** none.
- **Fingerprint:** `21d3736f981f`

### shared/rate-limit

- **Paths:** `:(glob)shared/rate-limit/**`
- **Purpose:** `shared-rate-limit` — the client-IP key the per-IP rate limiters bucket on:
  `RightmostXffKeyExtractor`, a `tower_governor` `KeyExtractor` keyed on the rightmost
  `X-Forwarded-For` entry (the one Traefik appends), falling back to the connection peer address.
  `tower_governor`'s `SmartIpKeyExtractor` takes the leftmost, client-forgeable entry, so a
  client could mint a fresh bucket per request.
- **Key entities:** `RightmostXffKeyExtractor`
- **Public interface:** `RightmostXffKeyExtractor`, a unit struct implementing
  `tower_governor::key_extractor::KeyExtractor` with `Key = IpAddr`. The limiter configuration
  (`per_ip_limit!`, the quotas) stays in each consumer.
- **Local-context kit:** `shared/rate-limit/src/lib.rs`, `shared/README.md`,
  `docs/src/dpe/operations.md`, `docs/src/editor/operations.md`
- **Depends on:** nothing in the workspace; third-party: axum, tower_governor
- **Used by:** areas/access/dpe (`dpe-server`), areas/access/server (`/telemetry/collect`),
  areas/deposit/editor (`editor-web`), areas/deposit/identity (`identity-web`),
  areas/deposit/server (`/telemetry/collect`)
- **Boundary rules:**
  - Depends on no service crate; holds no path into one (**structure**: its `deps` are third-party only and no service target grants it; **static-analysis**: `check-shared-paths.sh`, as for `shared-metadata`).
  - The key is the rightmost `X-Forwarded-For` entry, never the leftmost (**static-analysis**: the
    crate's tests). Every per-IP limiter keys on this extractor; one keyed on the leftmost entry
    (`SmartIpKeyExtractor`) is bypassable by a forged header (**review**).
  - Correct only while Traefik is the sole hop in front of the service; a second proxy that
    appends to `X-Forwarded-For` shifts the trusted entry (**review**).
- **Durable state:** none.
- **Fingerprint:** `d32b8f246482`

### shared/stand-in

- **Paths:** `:(glob)shared/stand-in/**`
- **Purpose:** `shared-stand-in` — the reading side of the stand-in contract between the VRE bridge
  and `sync` and `media` (ADR-0002, `areas/deposit/ADR-0005`): a subtree root holds
  `<root>/<shortcode>/`, with the Ready token `.ready` and one directory per generation in it; a
  reader resolves a project through its token and reads only below the generation it names. Ends
  with the stand-ins.
- **Key entities:** `Generation`, `ReadyToken`, `Provenance`, `TokenError`, `InvalidToken`, `ReadyTokenPoll`,
  `LazyPoll`, `DEFAULT_POLL_INTERVAL`, `read_token`, `known_projects`, `EntryKind`
- **Public interface:** `TOKEN_FILE`, `REPLACEMENT_RECORD_FILE` (the bridge's replacement record, which no reader opens), `TOKEN_VERSION`;
  the names of the files the bridge writes into a generation (`SNAPSHOT_FILE`, `RIGHTS_RECORD_FILE`, `FILE_MANIFEST`);
  `READABLE_INTERIM_FORMAT_VERSIONS`, the interim format versions `sync-store` reads;
  `entry_kind(&Path) -> io::Result<EntryKind>`, what a path is, a symlink never followed; `Generation::parse(&str) -> Option<Generation>`;
  `is_server_id(&str) -> bool`;
  `ReadyToken::to_bytes` (the canonical encoding: compact JSON, fixed field order, one trailing
  newline) and `ReadyToken::parse(&[u8]) -> Result<ReadyToken, TokenError>`;
  `read_token(root, shortcode) -> Result<Option<ReadyToken>, TokenError>`,
  `generation_dir(root, shortcode, &Generation) -> Option<PathBuf>`,
  `known_projects(root) -> io::Result<Vec<String>>`;
  `ReadyTokenPoll::start(thread_name, root, interval, Arc<dyn Fn(&str) + Send + Sync>)` and
  `ReadyTokenPoll::add`, the Ready-token poll each reader runs over its own subtree;
  `LazyPoll::{new(thread_name, root), with_interval, subscribe}`, which holds a reader's poll, started by its
  first `subscribe` and every `DEFAULT_POLL_INTERVAL` (30 s) unless told otherwise.
- **Local-context kit:** `shared/stand-in/src/lib.rs`, `shared/stand-in/src/poll.rs`, `shared/README.md`, `CONTEXT.md` (Generation,
  Ready token, Ready-token poll under Shared), `areas/deposit/docs/adr/0005-the-vre-bridge-feeds-the-access-areas-stand-ins.md`
- **Depends on:** shared/names (`is_shortcode`); third-party `serde`, `serde_json`, `thiserror`,
  `tracing`; `tempfile` in tests only
- **Used by:** areas/access/sync (`sync-store`) and areas/access/media (`media-store`), which resolve a
  project through its token, and each runs a `ReadyTokenPoll` of its own over its subtree through a `LazyPoll`; areas/deposit/vre-bridge (`vre-bridge-store`, the writing side;
  `vre-bridge-core`, the token's type, `is_server_id` and the reserved names; `vre-bridge-server`, the token it
  builds and the names it writes);
  areas/access/server's `testonly` package `//areas/access/server/testing` (`datei_bridge_fixture`, which
  writes a DaTEI project and its token as the bridge does, for `access-server`'s tests and `just datei-fixture`)
- **Boundary rules:**
  - Depends on no service crate; holds no path into one (**structure** + **static-analysis**:
    `check-shared-paths.sh`, as for `shared-metadata`).
  - Reading side only: writing a generation or a token, replacing or removing one, lives only in
    `vre-bridge-*`, so no reader holds the code to write the subtrees; the one exception is
    `access-server`'s `testonly` bridge fixture, in a package of its own that alone of `access-server`'s is
    granted (**structure**: `testonly` and `visibility`; **review** for the rest; not yet in code:
    a `just check` grep for write calls on the subtrees outside `vre-bridge-*`, not scheduled).
  - A symlinked project directory or token is refused (**static-analysis**: the crate's tests);
    `generation_dir` is a path only, so a reader refuses a symlink at and below it itself, through
    `entry_kind` (**static-analysis**: `sync-store`'s and `media-store`'s tests).
  - Nothing assumes more of the file system than an atomic rename within one directory: no
    file-system notifications, no directory exchange, since the subtrees may be NFS (**review**).
- **Durable state:** none; it reads the stand-in subtrees, which the VRE bridge owns.
- **Fingerprint:** `8f59344e23c2`

### shared/telemetry

- **Paths:** `:(glob)shared/telemetry/**`
- **Purpose:** `shared-telemetry` — the browser-beacon wire contract (`BeaconPayload`,
  `Signal` and its variants), origin and traceparent validation, and the `/telemetry/collect`
  collector that turns beacons into OTel metrics and structured logs. One implementation for
  both services.
- **Key entities:** `BeaconPayload`, `Signal`, `WebVitalSignal`, `ErrorSignal`, `LoafSignal`,
  `NavigationSignal`, `collect_route`, `collect_handler`, `process_signal`, `BROWSER_METRICS`,
  `PAGE_URL_NORMALIZER`, `is_allowed_origin`, `is_valid_traceparent`
- **Public interface:** `collector::collect_route(namespace, normalize_page_url)` — the only
  wiring point (`collect_handler` is `pub(crate)`); `beacon::*`,
  `origin::is_allowed_origin`, `traceparent::{is_valid_traceparent, validated_traceparent}`.
- **Local-context kit:** `shared/telemetry/src/beacon.rs`,
  `shared/telemetry/src/collector.rs`, `areas/access/dpe/public/telemetry.js`,
  `areas/deposit/editor/public/telemetry.js`, `docs/src/dpe/observability.md`,
  `shared/README.md`, `areas/access/dpe/server/fuzz/shims/beacon_payload.rs`
- **Depends on:** nothing in the workspace; third-party: serde, serde_json; axum, opentelemetry,
  tracing, url (collector only). No `tower_governor` — the rate limiter is each server's own.
- **Used by:** areas/access/server (`collect_route("dpe", dpe_server::normalize_page_url)`), areas/access/dpe (`dpe-server`'s `traceparent.rs`),
  areas/deposit/server (`collect_route("editor", …)`), areas/deposit/editor (`editor-web`'s copy of `traceparent.rs`), both servers' `traceparent.rs`,
  areas/deposit/identity (`identity-web`'s copy of `traceparent.rs`),
  the DPE fuzz targets (`//areas/access/dpe/server/fuzz`)
- **Boundary rules:**
  - Depends on no service crate; holds no path into one (**structure** + **static-analysis**,
    as for `shared-metadata`).
  - Page-URL normalization is each service's own `page_url.rs`, passed in as a function — a
    shared crate cannot hold one service's route table (**structure** — the argument is
    required).
  - `namespace` is a required argument so the instrumentation scope dashboards filter on
    (`dpe.browser`, `editor.browser`) cannot be omitted (**structure**).
  - The client module is a two-copy fork (`areas/access/dpe/public/telemetry.js`,
    `areas/deposit/editor/public/telemetry.js`); a new signal edits both, plus `beacon.rs`,
    `collector.rs` and the docs, in one commit (**review**).
  - Metric attributes stay bounded; high-cardinality data goes to logs (**review**).
- **Durable state:** none. Process-wide statics (`METER_SCOPE`, `PAGE_URL_NORMALIZER`,
  `BROWSER_METRICS`) make the crate one-service-per-process by construction. Three fuzz targets
  (`beacon_payload`, `origin_validation`, `traceparent_validation`) exist but `fuzz.yml` runs
  only DPE's two.
- **Fingerprint:** `ce246fbe0117`

### shared/datastar

- **Paths:** `:(glob)shared/datastar/**`
- **Purpose:** `shared-datastar` — a typed builder for Datastar action expressions
  (`@get(…)`, `@post(…)`), spliced into Maud attribute values, so no view crate writes an action
  as a string; a JS expression that guards the action or runs before it goes in through `when` or `after`, and
  every piece of JavaScript a builder takes is a `&'static str`. Attribute names stay Maud literals: Maud 0.27
  takes only literal tokens as names.
- **Key entities:** `get`, `post`, `submit_naming_focus`, `Get`, `Post`, `SubmitNamingFocus`
- **Public interface:** `get(path) -> Get` with `plus_js(expr)`, `retry_never()`, `form()`, `when(guard)`
  and `after(expr)`; `post(path) -> Post` with `submitter_first()` and `form()`; `submit_naming_focus()`
  with `when(guard)`. Both implement `Display`, not
  `maud::Render`; Maud escapes the splice. A missing option or verb is a new method here, with a
  test of its output; every state change is a POST (ADR-0004).
- **Local-context kit:** `shared/datastar/src/lib.rs`, `shared/README.md`,
  `docs/src/dpe/architecture.md` (Datastar Attribute Conventions),
  `areas/deposit/editor/CLAUDE.md` (Datastar attribute syntax, the `formaction` pitfall),
  `.github/scripts/check-datastar-attributes.sh` (the attribute-name grammar, no raw actions)
- **Depends on:** nothing; dev: maud
- **Used by:** areas/access/dpe (`dpe-web`), areas/deposit/editor (`editor-web`),
  areas/access/cpe (`cpe-components`), areas/access/datei (`datei-web`; `datei-server`'s tests)
- **Boundary rules:**
  - Depends on no service crate; holds no path into one (**structure** + **static-analysis**,
    as for `shared-metadata`).
  - `retry: 'never'` is only ever emitted together with `retryMaxCount: 0` (**structure**: one
    method emits both).
  - The path is percent-encoded for `'`, `` ` ``, `\` and a line break (`\n`, `\r`), so it cannot end the JS
    string it is written into (**static-analysis**: the crate's tests); a `plus_js` tail, a `when` guard, an `after`
    expression and `submit_naming_focus`'s guard are emitted verbatim and are each a `&'static str`, so no runtime
    value reaches them (**structure**).
  - Neither type implements `maud::Render` or escapes HTML: Maud's splice escaping is the only
    HTML escaping, and a second one would double-escape (**static-analysis**: the crate's `html!`
    test).
- **Durable state:** none.
- **Fingerprint:** `13be92b6a61c`

### shared/image-viewer

- **Paths:** `:(glob)shared/image-viewer/**`
- **Purpose:** `shared-image-viewer` — the `<image-viewer>` web component, an IIIF deep-zoom viewer on a
  vendored OpenSeadragon running in a shadow root, with a thin Maud builder. The Rust side renders attributes
  and serves bytes; every behaviour is in the bundled `assets/image-viewer.js`. Derived from `dsp-incubator
  shared/dasch-image-viewer`, reduced to the one engine; which engine is final is open (ADR-0007).
- **Key entities:** `Viewer`, `ViewerOptions`, `HomeFit`, `SourceMeta`, `Auth`, `Asset`, `asset`, `head_tag`,
  `ASSET_PREFIX`, `ImageViewer` (the JS element class), `VIEWER_OPTIONS` (the JS options allow-list)
- **Public interface:** `Viewer::new(id, tile_sources)` with `auth`, `navigator`, `sequence`, `adjust`,
  `label`, `fallback`, `chrome`, `page`, `options` (a `ViewerOptions`: serde, `merged`, `validate`),
  `source_meta` (one `SourceMeta` label and link per source) and `lazy`, rendered through `maud::Render`; `asset(path) -> Option<Asset>`,
  traversal-proof (an empty, `.` or `..` segment is refused), over an enumerated `include_bytes!` table;
  `head_tag(prefix)`, the module tag at the prefix the host serves the files under. The element's
  attributes, events, JS methods and its trigger protocol (`a[data-iv-target]` links a host writes) are
  its README's contract.
- **Local-context kit:** `shared/image-viewer/README.md`, `shared/image-viewer/src/lib.rs`,
  `shared/image-viewer/assets/image-viewer.js`, `shared/README.md`,
  `docs/adr/0007-cpe-joins-the-access-area-as-its-second-capability.md`,
  `.github/scripts/check-capability-deps.sh` (the `image-viewer` role and `SHARED_ROLES`)
- **Depends on:** maud, serde, serde_json
- **Used by:** areas/access/cpe (`cpe-components`, `cpe-web`, `cpe-server`, which serves the files under
  `_static/image-viewer/`), areas/access/datei (`datei-server`, which serves the files under
  `{base}/_static/image-viewer/`; `datei-store`, which reads a configured viewer's options as `ViewerOptions`;
  `datei-web`, which renders a view's image pane and modal viewers)
- **Boundary rules:**
  - Depends on no crate of this repository (**structure**: no first-party target grants it), and on no
    web framework or database crate (**static-analysis**: `check-capability-deps.sh`, the `image-viewer`
    role applied to `shared/image-viewer` by name, a missing package failing); that it depends on `maud`,
    `serde` and `serde_json` alone is **review**.
  - `VIEWER_OPTIONS` in `image-viewer.js` and the fields of `ViewerOptions` are one list with matching
    JSON kinds (**static-analysis**: `tests/render.rs`); a key's OpenSeadragon option, and whether it is a
    gesture, is **review**.
  - Holds no route and no host's URL: each host serves `asset` with `nosniff` under its own prefix and
    passes that prefix to `head_tag` (**review**; the hosts' tests pin the served files).
  - Every file under `assets/` has a row in `ASSETS` (**static-analysis**: the crate's tests); the vendored
    OpenSeadragon files are checked against `assets/vendor/VENDOR.lock` by hand, not by
    `just verify-checksums` (**review**).
  - Its markup with none of the optional builders set is what CPE renders, so a change to it is a change to
    CPE (**static-analysis**: the crate's render tests and CPE's snapshots).
- **Durable state:** none.
- **Fingerprint:** `720b1315ca6c`

### dsp-cli

- **Paths:** `:(glob)dsp-cli/**`
- **Purpose:** `dsp-cli` — an AI-agent-friendly command-line client for the DaSCH Service
  Platform: it talks to a DSP-API server using researcher vocabulary (data-models,
  resource-types, fields) instead of DSP-API's raw RDF/JSON-LD surface. Read-only in v1,
  covering the VRE only; the Deposit, Archive and Access moduliths are future targets, all
  reached over the wire. A root peer of the areas (ADR-0002), not a member of one: no area
  depends on it, and it is a client of every area.
- **Key entities:** `DspClient`, `HttpDspClient`, `Renderer`, `Diagnostic`, `Config`, `AuthCache`,
  `UpdateCheckCache`
- **Public interface:** the `dsp` command surface (`auth`; `vre project | data-model |
  resource-type | resource | vocabulary | sparql`; `docs`); the `dsp-cli` crate published on crates.io (`cargo publish` from its standalone `dsp-cli/Cargo.toml` and `dsp-cli/Cargo.lock`; Bazel builds the binary as
  `//dsp-cli:dsp`, whose version in `dsp-cli/BUILD.bazel` release-please updates with the manifest's). Its lib target `dsp_cli` exists for the crate's own tests, not for other crates.
  Besides DSP-API, the binary calls one other endpoint: the crates.io sparse index, for the update
  check (dsp-cli/ADR-0015).
- **Local-context kit:** `dsp-cli/CLAUDE.md`, `dsp-cli/CONTEXT.md`, `dsp-cli/BUILD.bazel`, `dsp-cli/src/cli/mod.rs`,
  `dsp-cli/src/client/mod.rs`, `dsp-cli/src/render/mod.rs`, `dsp-cli/src/diagnostic.rs`,
  `dsp-cli/tests/cli.rs` (the binary tests and the corrupt-cache log-leak guard, DEV-7446; their
  mocks are `dsp-cli/tests/support/mod.rs`), `docs/src/dsp-cli/architecture.md` (the crate layout,
  layers and `Renderer` methods; dsp-cli/ADR-0008 records the decision). Next reads:
  `docs/src/dsp-cli/overview.md` (the vision), `docs/src/dsp-cli/testing-strategy.md`
  (dsp-cli/ADR-0009), `dsp-cli/docs/adr/CLAUDE.md` (ADR rules and the qualified citation form)
- **Depends on:** nothing in the workspace; third-party: clap, reqwest (blocking, rustls), rustls (the ring provider), serde,
  serde_json, toml, tracing, tracing-subscriber, thiserror, chrono, jsonwebtoken, semver, dotenvy,
  dirs, percent-encoding, rpassword; in tests insta, wiremock, tokio (for wiremock only),
  assert_cmd, predicates, tempfile. Not `url` (`src/config/mod.rs` says why)
- **Used by:** — (top of the dependency graph; a published binary)
- **Boundary rules:**
  - No dependency on an area crate (**structure**: no area target grants `dsp-cli`; `cargo publish --dry-run
    --manifest-path dsp-cli/Cargo.toml` and `cargo test` against it in `check.yml` still check the packaging).
  - A `shared-*` dependency only if that crate is itself published to crates.io (**structure** today: no
    `shared-*` target grants `dsp-cli`; the dry run fails on an unpublished one).
  - Integrates with an area over its public HTTP surface only, never by Rust import
    (**review**).
  - Live tests never run in the default suite (**structure**: their targets are `manual`, outside
    `bazel test //...`; **static-analysis**: `check-live-tests-ignored.sh`, run by `just check`, keeps them
    `#[ignore]`d); CI runs them strict against a pinned
    stack in `dsp-cli-drift.yml` (dsp-cli/ADR-0009).
  - No DSP-API vocabulary (`ontology`, `class`, `property`, `export`) above `src/client/`
    (dsp-cli/ADR-0001); renderers write data, never logs; no async runtime outside tests
    (dsp-cli/ADR-0008); anything `lib.rs` does not re-export is internal (**review** — the
    *Code conventions* and *Review checklist* in `dsp-cli/CLAUDE.md`).
  - Unit-test mocks (`MockDspClient`) are local to each action file; `tests/support/mod.rs` is
    reachable from integration tests only (**structure**, Rust visibility).
  - A test that asserts on tracing or log output runs the real binary in `tests/cli.rs`, never
    in-process with a thread-scoped subscriber (**review**; DEV-7446, the comment in `tests/cli.rs`).
  - `dsp-cli/CHANGELOG.md` is written by release-please, never by hand (**review**).
- **Durable state:** `~/.config/dsp-cli/auth.toml` (the token cache) — single writer, dsp-cli's
  `AuthCache`; `~/.config/dsp-cli/update_check.toml` (the update-check cache, dsp-cli/ADR-0015) —
  single writer, the `update` module. Both are written atomically (a temporary file, then a rename).
  It reads `.env` from the current directory and never writes it.
- **Fingerprint:** `c5cbcd619bc4`

### areas/archive (Spycherli)

- **status: planned**
- **Paths:** `:(glob)areas/archive/**` (today only `areas/archive/CONTEXT.md`)
- **Purpose:** The Archive Area — the OAIS archive of the platform, working name Spycherli:
  the intent-protocol edge producers submit to, the validation workers, a leader-elected
  coordinator over a NATS JetStream hot log, and the sealed, URN-keyed store on two S3
  replicas plus tape. Feeds every Access-Area read side with NATS pointers plus immutable S3
  payloads. Nothing is implemented here yet; the vocabulary and the boundary commitments are
  in `areas/archive/CONTEXT.md`.
- **Key entities:** (design vocabulary) `Resource`, `Representation`, `Deposition`,
  `DepositAgreement`, `PreservationAction`, `AccessPolicy`, `Ingest Intent`, `Preservation File`,
  `Service File`, `ARK`
- **Public interface:** the intent protocol (`RegisterIngestIntent`, `CompleteUpload` over
  HTTPS + mTLS, presigned S3 upload); the read-side notification contract (NATS pointers,
  S3 snapshots and deltas); the internal `CommandAPI` for preservation admin tooling.
- **Local-context kit:** `areas/archive/CONTEXT.md`, `CONTEXT.md`,
  `docs/adr/0002-areas-at-the-repository-root.md`, `docs/adr/0003-one-modulith-per-area.md`,
  `shared/metadata/src/lib.rs`
- **Depends on:** shared/metadata (expected, for the contract at the SIP boundary);
  otherwise nothing in this repository
- **Used by:** areas/deposit/editor (target: submits SIPs over the intent protocol), the Access Area
  services (target: consume the notification stream)
- **Boundary rules:** Preservation storage is exclusive to this area — no other component
  reaches into the sealed store, the log, or Preservation File bytes; internal producers get no
  shortcut past the intent protocol; DAO is this area's language and appears only at its
  boundaries (`areas/archive/CONTEXT.md` → Boundary commitments; **docs-only** until code exists, then
  **structure** via Bazel visibility).
- **Durable state:** the sealed store, the hot log, the ingest (quarantine) and Access buckets —
  **single writer:** this area's coordinator and workers.
- **Fingerprint:** none

### vitrinli

- **status: planned**
- **Paths:** `:(glob)vitrinli/**` (today only `vitrinli/CONTEXT.md`; the code is sipi, maintained
  separately until it moves in)
- **Purpose:** Vitrinli — the media engine library, sipi under its new name and mid-way through
  a C++ to Rust rewrite: IIIF Image API rendering, range-served downloads, Service File
  derivation. Neither a service nor a capability (ADR-0003): no routes, no tables, no
  authentication; everything area-specific arrives through the traits its interface accepts.
  A `media` capability in each area depends on it — the Deposit Area's over uploaded
  Originals (and has it derive Service Files for previews), the Access Area's over the
  Service Files the archive produced — which is why it is a root peer and not an area member
  (ADR-0002).
- **Key entities:** (design vocabulary) Media delivery, Bitstream delivery, Derivation; the
  traits Byte source, Authorisation check, Derivation sink; `Original`, `Service File`
- **Public interface:** the library's Rust API — the three roles and the traits they take. No
  HTTP surface of its own; each area's `media` capability owns the routes.
- **Local-context kit:** `vitrinli/CONTEXT.md`, `docs/adr/0001-bazel-builds-the-monorepo.md`,
  `docs/adr/0002-areas-at-the-repository-root.md`, `CONTEXT.md` (the file vocabulary under
  Shared), `areas/archive/CONTEXT.md` (where Service Files come from),
  `shared/telemetry/src/lib.rs` (the beacon collector it may mount)
- **Depends on:** nothing in this repository is expected beyond `shared-*` crates
- **Used by:** the `media` capability of the Deposit Area modulith (today's areas/deposit/editor
  area, no entry yet) and areas/access/media (built at its minimum, without Vitrinli); each will
  implement Vitrinli's traits over its own store and owns the routes
- **Boundary rules:** depends on no area crate and knows no area's session, rights or storage
  (**structure** via Bazel visibility once it arrives); every trait has one implementation per
  area's `media`, so each seam is real; the Access Area's `media` feeds it only archive-made
  Service Files from the Access bucket, the Deposit Area's only Originals it holds; neither
  path reads a Preservation File (`vitrinli/CONTEXT.md` → Boundary commitments; **docs-only**
  until code exists).
- **Durable state:** none. What is servable and where is a `media` capability's tables, in its
  area's database — **single writer:** that area's `media` (target design).
- **Fingerprint:** none

### chischtli

- **status: planned**
- **Paths:** `:(glob)chischtli/**` (today only `chischtli/CONTEXT.md`; the engine is designed and
  built separately until it moves in)
- **Purpose:** Chischtli — the triplestore engine library, the in-house replacement for Fuseki:
  an embedded RDF store with graph-granular write dispatch, exact update deltas, full-text
  search and optional SHACL validation on update. Neither a service nor a capability
  (ADR-0003): no routes, no authentication, no opinion about which graphs exist. Its unit of
  ownership is the named graph; each graph has exactly one writing capability. One instance per
  area's modulith — the Access Area's holds the archive projection written by `sync` and the
  settings graphs written by `profile`; the Deposit Area's holds the working graphs of data
  creation — which is why it is a root peer and not an area member (ADR-0002).
- **Key entities:** (design vocabulary) Named graph, Owning capability, Update, Query,
  Full-text index, Shape validation, Projection, Working store
- **Public interface:** the library's Rust API — open an instance, dispatch an Update to a named
  graph, run a Query, maintain a Full-text index, validate against shapes. No HTTP surface of its
  own; the owning capabilities expose what may be read through their ports.
- **Local-context kit:** `chischtli/CONTEXT.md`, `docs/adr/0002-areas-at-the-repository-root.md`,
  `docs/adr/0003-one-modulith-per-area.md`, `CONTEXT.md`, `areas/archive/CONTEXT.md` (the data
  products `sync` rebuilds from), `areas/access/CONTEXT.md` (the reading side today)
- **Depends on:** nothing in this repository is expected beyond `shared-*` crates
- **Used by:** the Access Area modulith — `sync` (areas/access/sync; writer of the
  archive projection once it moves onto Chischtli), `profile`
  (writer of its settings graphs), with DPE, CPE and the SPARQL endpoint reading through
  `sync`'s ports; the Deposit Area modulith — the data-creation capability (writer of the working
  graphs); all planned
- **Boundary rules:** depends on no area crate and knows no area's session, rights or graph
  names (**structure** via Bazel visibility once it arrives); every named graph has one writing
  capability and non-owners read only through that owner's ports, never by opening the store
  (**review**, then **structure** once the store handle is visible only to owning capabilities);
  the Access Area's projection is written by `sync` alone and only from the archive's data
  products (`chischtli/CONTEXT.md` → Boundary commitments; **docs-only** until code exists).
- **Durable state:** the named graphs of each instance — **single writer per graph:** its owning
  capability (`sync`, `profile`, data creation); the Access-Area projection is disposable and
  rebuilt from snapshot plus replay, never repaired in place (target design).
- **Fingerprint:** none

### areas/access/cpe

- **Paths:** `:(glob)areas/access/cpe/**` — today `ports/` (crate `cpe-ports`), `core/` (crate
  `cpe-core`), `components/` (crate `cpe-components`, with its stylesheets in `components/style/`),
  `store/` (crate `cpe-store`, with its schema in
  `store/schema.sql`), `store-build/` (crate `cpe-store-build`), `web/` (crate `cpe-web`), `server/` (crate `cpe-server`), `projects/` (one folder per project,
  `projects/incunabula/` so far), `public/` (CPE's shared static files and its own `cpe.js`, with the vendored `datastar.js` in
  `public/vendor/`), `web-e2e-tests/` (the Playwright suite on Incunabula,
  `just test-e2e-cpe`, run by `a11y-cpe.yml`) and `CONTEXT.md` (CPE's vocabulary and what its port serves)
- **Purpose:** CPE, the Configurable Presentation Environment — a second Access-Area
  hypermedia server rendering project-specific presentations over the same data as DPE,
  configured per project. A project's KDL, narrative and curation are deposited files read at activation
  through a second port, for bytes, against areas/access/media; in the target both ports serve rights, the
  store keeps them per row and CPE filters every request on them, as the anonymous consumer until an
  authorisation mechanism exists (ADR-0012, ADR-0013; not yet in code). Incunabula's are in `media`'s stand-in directory,
  `areas/access/media/data/0803/`. `ports/`, the domain crate `core/`, the component library
  `components/`, the read-side store `store/`, its builder `store-build/`, the page assembly `web/`
  and the host crate `server/` are here, and areas/access/server mounts the host crate's router
  under `CPE_BASE`. CPE's crates are changed here and vendored back by the incubator (ADR-0007). Its image viewer is
  shared/image-viewer (`shared-image-viewer`), which `cpe-components`, `cpe-web` and `cpe-server` use. `cpe-components` renders what `cpe-core`'s IR describes, as
  Maud functions; its seven stylesheets are plain files that the crate neither embeds nor serves: `cpe-server` does. `cpe-store` is the derived read model (ADR-0008):
  one in-memory SQLite database per project, opened from SQL text over `schema.sql`, and the query layer
  over it. `cpe-store-build` is the remodelling (ADR-0007): a pure library that turns a project snapshot and
  the `remodel {}` block of the project's KDL into the store's rows, with the project's hook where the block
  declares one, and renders them as that SQL text. `cpe-web` is the page assembly: `Project`, a project loaded
  from its KDL, its store's SQL text and its narrative, and the functions that render a page, the compound
  viewer's fragment, the overview of the projects, the not-found pages and the offline page of a failed project
  from `cpe-components`' parts; it
  holds no routes. `public/` holds
  the files every CPE page refers to (two logos, the fingerprint, Datastar, and `cpe.js`, CPE's own script for
  the longer logic its DataStar attributes call). `cpe-server` is the host crate, a
  facade in the shape of `dpe-server`: `CpeConfig`, and `Cpe` with its router and its activation. The router's
  root, which is the base with and without a trailing slash, is the overview of the loaded projects that are not hidden (ADR-0007). Activation
  loads every project folder that holds a `SHORTCODE`, from the files the bytes port serves for that
  shortcode and a store built from the archive projection port's snapshot, and a project that fails to
  activate answers 503 on its own prefix with the offline page in CPE's bare chrome, and one with no Ready token 404,
  while the others are served (ADR-0007); before activation every path answers a plain 503 page that loads no file.
  One response layer over the activated router gives every 404 `Cache-Control: no-store`. The crate also serves the stylesheets and `public/` from a
  compiled-in table, `cpe.js` with `Cache-Control: no-cache` and an `ETag`. A project's folder under `projects/` holds its `SHORTCODE` and the documents describing its
  data, and no code; until `media` serves assets at request time, it also holds its `assets/`. A
  hook is a module of the builder and a `HOOKS` row, a project component a `PROJECT_RENDERERS` row (ADR-0007).
- **Key entities:** `ArchiveProjection`, `ProjectSnapshot`, `Resource`, `Annotation`,
  `Motivation`, `DataArk`, `DATA_ARK_PREFIX`, `Provenance`, `ChangeListener`, `FakeArchiveProjection`,
  `contract::violations`, and the bytes port `DepositedFiles`, `FilesError`, `FakeDepositedFiles` and its name
  rules `is_shortcode` and `is_file_name` (from `shared-names`, re-exported); an annotation (Region, LinkObj) is an ordinary `Resource`, found by
  `Resource.annotation`, never by `class`; every `Resource` carries its plain data ARK, whose
  shape the contract checks (`Violation::MalformedDataArk`) and whose derivation is the
  adapter's (`sync-store`'s `ark.rs`). In `cpe-core`: the KDL config language
  (`validate::load_config`, `validate::load_remodel`, `validate::named_narratives` (the narrative files a KDL
  names, for activation to ask the bytes port for, and the data-free check of shipped inputs), `validate::check_site`
  (the site-block checks that need no data and no assets, for the data-free check), `ConfigLoadError`, `ConfigError`),
  its validation against a project's facts (`ValidationContext`, `validate::facts::ProjectFacts`),
  the IR a valid configuration lowers to (`ir::SiteConfig`, `ir::Component`, `ir::DocumentMode` (how
  `resource-detail document=` shows a resource's PDF), `remodel::Remodel`, with `Remodel::reads_curation`,
  and `remodel::RemodelDocuments`, the documents class with its file base and rights),
  CPE's presentation types (`ir::Resource`, `ir::Property`, which are not `cpe_ports::Resource`) and
  the diagnostics a broken one produces (`Diagnostic`, `DiagnosticKind`, `ValidationReport`), and the URLs
  CPE writes (`url::Base`, `url::ProjectUrls`, `url::StaticDir`). In
  `cpe-components`: the component modules under `component` (`editorial`, `narrative`, `markdown`,
  `resource_list`, `facet_panel`, `search_bar`, `resource_detail`, `media`, `compound_viewer`, `annotation`,
  `data_links`, `breadcrumb`, `values`, `links`, with `context::RenderContext` as what a renderer is given),
  `chrome`'s message catalogue (`chrome::ChromeMsg`, the interface's own strings in every language) and the
  per-project components under `component::project`, found through the `(project, name)` registry
  `PROJECT_RENDERERS` (private to the crate). In `cpe-store`: `db::ProjectStore` (one project's store and the
  owner of its connection: `open` takes SQL text, `facts`, `build_search_indexes`, `data_arks` and `reads` are
  what a caller does with it), `DbError`, `query::LiveProjectFacts` (the store's `ProjectFacts`),
  `query::reads::ProjectReads` (the composite reads), `query::page::page_data` (a request's `PageData`),
  `query::search_index_name`, `QueryError`. In `cpe-store-build`: `build` (the one
  entry), `CuratedValues` (`parse`, the curation file's reader, and `none`), `CuratedValue`, `CurationFault` and
  `InvalidCuration`, `store::Store` and `store::Table` (the built rows), `sql::to_sql` and `sql::header` (the SQL text),
  `SCHEMA_SQL`, `error::BuildErrors` and `error::Rule` (every refusal has a rule), `hook::Hook` and
  `hook::Draft` (the seam a hook works through), `hooks::HOOKS` and `hooks::resolve` (the table of hooks, by
  project id, the name of the project's folder; `resolve` sees no host's rows). In `cpe-web`: `project::Project` (the loaded project; `Project::load`, `page_data`,
  `get_resource`) and `project::LoadError`, `page::render_page`, `page::render_compound_fragment` and
  `page::CompoundFragmentOutput`, `page::render_site_index` and `page::ProjectTeaser` (the overview and one
  project on it, from `Project::teaser`), `page::render_not_found_project`, `page::render_not_found_site`,
  `page::render_browse_breadcrumb_for_page`, `page::SearchFragmentSurface`, `page::document_head`, `page::Indexing`
  (whether a document carries the robots meta, `NoIndex` for a Hidden project),
  `share_link::compose_canonical_query`, `share_link::compose_absolute_url`, `share_link::ViewSurface`. In
  `cpe-server`: `CpeConfig` (`CPE_PROJECTS_DIR`, `CPE_PUBLIC_ORIGIN`, `CPE_BASE`, and `hidden_shortcodes`, which the
  host sets and no file or variable of CPE's does), `Cpe` (`new`, `activate`, `router`,
  `base`, `projects`; `from_sql_folders` is test support and compiles for tests only), `ProjectSummary`,
  `MatchedRoute` (the route template a response carries in its extensions, for the host's request span), and
  `validate` with `Validation`, `ProjectReport`, `ProjectOutcome` and `InputsCheck` (every project loaded once without serving,
  for the host's strict check, and given an inputs directory the data-free check of what it ships per project; diagnostics as text)
- **Public interface:** `cpe-server`'s `Cpe` and `CpeConfig`: the router, mounted by areas/access/server
  at `Cpe::base()` on the area's origin beside DPE's routes, and `Cpe::follow` and `Cpe::activate`, which take both ports. No `pub` item of
  `cpe-server` names a type of another CPE crate, `cpe-ports`' excepted, with one exception: the `hooks` parameter of the
  `#[doc(hidden)]` `Cpe::activate_with_hooks` and `Cpe::follow_with_hooks` names `cpe_store_build::hook::Hook`, so a host
  that supplies its own projects' hooks depends on `cpe-store-build` as well. Such a host builds this tree outside this
  repository; nothing here calls them, and no target here but `cpe-server` may depend on `cpe-store-build`.
  `cpe/ports` is not an interface CPE offers but the ports CPE consumes: `ArchiveProjection`, which `sync` implements, and `DepositedFiles`, which `media` implements. `pub` in `cpe-core` and in `cpe-components` means visible
  to CPE's other crates, not to a host: no crate of this repository outside the capability depends on either. The
  same holds for `cpe-store`, whose `pub` surface names no `rusqlite` type, and for
  `cpe-web`, whose `pub` items are what `cpe-server` calls.
- **Local-context kit:** `areas/access/cpe/CLAUDE.md` (the agent runbook), `areas/access/cpe/CONTEXT.md`,
  `docs/src/cpe/architecture.md`, `docs/src/cpe/component-library.md`, `areas/access/cpe/ports/src/lib.rs`,
  `areas/access/cpe/core/src/lib.rs`, `areas/access/cpe/components/src/lib.rs`,
  `shared/image-viewer/src/lib.rs`, `areas/access/cpe/store/src/lib.rs`,
  `areas/access/cpe/server/src/lib.rs`, `areas/access/cpe/server/src/activation.rs`,
  `areas/access/cpe/ports/src/snapshot.rs`, `docs/adr/0007-cpe-joins-the-access-area-as-its-second-capability.md`,
  `docs/adr/0008-a-reading-capability-may-keep-a-derived-read-model.md`,
  `docs/adr/0012-build-time-inputs-come-through-two-channels-one-consumer-each.md`,
  `docs/adr/0013-authorisation-is-decided-centrally-and-enforced-locally.md`,
  `docs/adr/0002-areas-at-the-repository-root.md`, `areas/access/CONTEXT.md`, `areas/access/media/CONTEXT.md`,
  `areas/access/dpe/server/src/lib.rs` (the `Dpe` surface to copy), `areas/access/server/src/serve.rs`
  (where it is mounted), `shared/metadata/src/lib.rs`,
  `docs/src/mosaic/component-api-conventions.md`, `docs/adr/0003-one-modulith-per-area.md`
- **Depends on:** `cpe-ports` depends on `std` and `shared-names` alone. `cpe-core` depends on `kdl`,
  `pulldown-cmark`, `percent-encoding` and `thiserror`, and on no CPE crate, `cpe-ports`
  included. `cpe-components` depends on
  `cpe-core`, `shared-datastar` and `shared-image-viewer`, and on `maud`, `pulldown-cmark` and `tracing`. `cpe-store` depends on
  `cpe-core`, and on `rusqlite`, `thiserror` and `tracing`. `cpe-store-build` depends on `cpe-core` and
  `cpe-ports`, and on `serde_json`, `thiserror` and `unicode-normalization`; it does not depend on `cpe-store`
  and reads `store/schema.sql` with `include_str!`; its tests alone depend on `sync-store` and `rusqlite`.
  `cpe-web` depends on `cpe-core`, `cpe-store`, `cpe-components` and `shared-image-viewer`, and on `maud`
  and `thiserror`; its tests read `components/style/` and `public/vendor/datastar.js` with
  `include_str!`. `cpe-server` depends on `cpe-core`, `cpe-ports`, `cpe-store-build`, `cpe-web`, `cpe-components`
  and `shared-image-viewer` (on `cpe-store` through `cpe-web` only; **structure**: `cpe_store` grants `cpe-web`
  alone), and on `axum`, `tower`, `datastar`, `figment`,
  `maud`, `serde`, `futures-util`, `percent-encoding`, `thiserror` and `tracing`; it reads `components/style/` and
  `public/` with `include_bytes!`; its tests alone depend on `sync_store_for_tests`, `media_store_for_tests` (the
  `testonly` variants of `sync-store` and `media-store`), `sha2`, `tempfile` and `tokio`, and on `figment`'s `test`
  feature.
  No CPE crate depends on
  modules/mosaic (ADR-0007). The crates still to come: shared/metadata, shared/telemetry (expected); never
  DPE's domain, store or web crates, and never `sync`'s or `media`'s store or Chischtli (ADR-0008, ADR-0012), a
  test-only dependency on `sync_store_for_tests` or `media_store_for_tests` excepted (ADR-0008). The two
  `cpe/ports` edges are CPE's port against areas/access/sync, `ArchiveProjection`, which `sync-store`
  implements, and its bytes port against areas/access/media, `DepositedFiles`, which `media-store` implements.
  Ports between CPE and DPE remain hypothetical, each with its own consumer (ADR-0003): what CPE needs from DPE,
  CPE declares in `cpe/ports` and DPE implements; what DPE needs from CPE, DPE declares in
  `dpe/ports` and CPE implements, depending on `dpe/ports` alone. A *concept* both need lives
  in `shared/`; a shape never does
- **Used by:** areas/access/sync (`sync-store`, the provider, depending on `cpe-ports` to
  implement `ArchiveProjection` as `LiveArchiveProjection`); areas/access/media (`media-store`, the provider,
  depending on `cpe-ports` to implement `DepositedFiles` as `LiveDepositedFiles`); `cpe-components` is the consumer of `cpe-core`, and `cpe-web` and `cpe-server` are its consumers; `cpe-store` is a consumer of `cpe-core`, and `cpe-web` is its consumer; `cpe-web` is a consumer of `cpe-core`, `cpe-store` and `cpe-components`, and `cpe-server` is its consumer; `cpe-store-build` is a consumer of `cpe-core` and `cpe-ports`, and `cpe-server` is its consumer; areas/access/server (`cpe-server`, mounted beside DPE, and `cpe-ports` for the traits of the adapters it constructs from `sync-store` and `media-store`; **structure**: only `cpe_server` and `cpe_ports` grant `//areas/access/server`, so `core`, `web`, `api-*` and `cpe-store` stay out of reach)
- **Boundary rules:** a capability of the Access Area's modulith (ADR-0003) — its own tables,
  ports as described under Depends on, no shared shape; and the platform-wide style commitment
  in `## Conventions`, a hypermedia server serving the browser directly, no BFF, no SPA.
  That `cpe/ports` reaches only `std` and `shared-*` is **static-analysis** (`check-capability-deps.sh`,
  the `ports` role, for third-party crates) and **structure** (`visibility`, ADR-0003). The dependency seam
  is **structure** (ADR-0007): every CPE target is private and lists its consumers in `visibility`, so an
  edge outside the lists fails analysis. Outside `areas/access/cpe/` only `cpe-ports` (granted to
  `areas/access/server`, `sync/store` and `media/store`) and `cpe-server` (granted to `areas/access/server`) are
  reachable; no `modules/mosaic/` target grants a CPE package; no CPE library grants `cpe-core`, so it stays a
  leaf; `cpe-store` is granted to `cpe-web` alone, `cpe-store-build` and `cpe-web` to `cpe-server` alone,
  `cpe-ports` inside CPE to `cpe-server` and `cpe-store-build`. A new CPE crate is private until a consumer is added to its `visibility`, and a
  store that comes to answer a CPE port adds its package to `cpe_ports`' list. `sync-store` and `media-store`
  reach CPE only as `testonly` variants (ADR-0008, ADR-0012). Files cross the seam the same way, by
  `exports_files` and `filegroup` grants. The third-party rules every capability shares are **static-analysis**
  (`check-capability-deps.sh`, by role, read from `BUILD.bazel`; ADR-0003, ADR-0007): `cpe-core` names no web
  framework, Maud or database crate, `cpe-components` no web framework or database crate,
  and `cpe-web`, which holds no routes, no web framework. **Review**: `cpe-store`'s own dependency list (no
  `maud`, no `axum`).
  `cpe-store`'s `ProjectStore` owns a project's connection in a `Mutex`, and no `pub` item hands out the
  connection or a guard, so every lock is taken inside the crate and none can be held across an `.await`
  (**structure** for a caller outside the crate: the field and `ProjectStore::lock` are not `pub`; that neither
  is widened and no `pub` function returns a guard is **review**). Inside the crate a lock is short-scoped
  and a read never calls a read while it holds one (**review**). Among CPE's library targets `rusqlite`
  is named by `cpe_store` alone; `cpe-store-build` names it in its test targets only (**review**), and the
  driver's error reaches a caller only inside `cpe-store`'s wrapper, which has no source and names no driver
  type (**static-analysis**: two tests in `store/src/db.rs`, over a failed load and a failed query). Debt: a read runs on the async worker thread that
  serves the request, as in the prototype, and a project's requests wait on one `Mutex`; moving the reads to
  `spawn_blocking` or to `deadpool-sqlite`, as the editor does, changes concurrency and is a follow-up. The
  pages `cpe-web` renders are pinned by its 30
  snapshots, and every validation rule by a fixture project under `web/tests/projects/`
  (**static-analysis**). Every URL CPE writes is built by `cpe_core::url` from the base, `CPE_BASE`, which
  `Cpe::base()` returns and a host mounts the router at; `cpe-server`'s `base_tests` crawl Incunabula and the
  fixture projects under `/cpe` and fail on a URL outside it on a page they reach (**static-analysis**); that a
  URL is built through that module at all, and not joined by hand, is **review**. `public/vendor/datastar.js` is checked against its README by `just verify-checksums`
  (**static-analysis**), and is shared with `datei-server` through the `datastar_js` filegroup of `areas/access/cpe/BUILD.bazel`, the one
  CPE target granted outside the capability that is not a crate (ADR-0007, seam rule 1); the three SVG files in `public/` are DaSCH's own and carry no checksum.
  `cpe-components` splices rendered Markdown, and nothing else, through `PreEscaped` (**review**; DPE's
  three-site rule does not apply here); the number of `PreEscaped(` call sites per file of its non-test code is
  pinned, so a new site cannot land unreviewed (**static-analysis**: the crate's test
  `pre_escaped_call_sites_match_the_pinned_table` in `src/lib.rs`, which does not see a splice without call syntax). `cpe-store-build`'s library reads nothing but what it is given, and its generic code names no project
  (**static-analysis**: the source searches of its `tests/it/hygiene.rs`. The second holds for Incunabula
  alone: the search is for the hand-kept list `PROJECT_NOUNS`, and nothing checks that a second project's
  nouns are added to it, **review**); a hook and the `hook` node of its
  project's block are held to each other by `build` (**run-time**) and by `tests/it/hooks.rs`
  (**static-analysis**). Below its header, the SQL text it renders for Incunabula equals the prototype's
  committed `data.sql` byte for byte; the header names both ports (ADR-0007;
  **static-analysis**: that file is not here, and two tests of `cpe-server` hold the text below the header and the
  whole text to their lengths and SHA-256). In `cpe-server`: no `pub` item names a type of another CPE crate but
  `cpe-ports`, except the `hooks` parameter of the two hidden `*_with_hooks` methods (**static-analysis**: the crate's
  test `no_pub_item_names_another_cpe_crate`, a text check over `lib.rs` and `config.rs`, and
  `the_boundary_exception_is_the_hooks_parameter_alone`); CPE never stops its host, so no constructor fails, `activate` returns nothing and
  catches a panic, and a project that fails to load answers 503 with `Retry-After` and `Cache-Control:
  no-store`, never 404, while one with no Ready token answers CPE's 404, as a path that names no project does
  (**static-analysis**: the tests of its `activation` module, which hold a panic inside
  one project's load; a panic outside it is caught too, and that is **review**, as is a binary built with
  `panic = "abort"`); no request path is joined
  onto a directory (structural where a request is answered, since `AssetInventory::serve` and
  `static_files::serve` are given strings; **review** in `discovery`, the one module that reads the disk);
  the crate's own code cannot name either adapter (**structure**: `sync-store` and `media-store` grant
  `cpe-server` only their `testonly` variants, which a library cannot depend on); that a host feeds a store through `Cpe::follow` or `Cpe::activate` and the
  ports, and not through `Cpe::from_sql_folders` (a committed `data.sql`, with the configuration and
  narrative read from the folder: test support), is **structure**: that loader compiles under `#[cfg(test)]`
  only; activation reads a project's configuration, narrative and curation through the
  bytes port only, refuses a project whose KDL declares another shortcode than its `SHORTCODE` or that shares
  its shortcode with another folder, and leaves a project whose block reads a curated key and that deposited
  no curation file not ready (**static-analysis**: the tests of its `activation` and `discovery` modules); a request's origin, where none is configured, is taken from `Host` and
  `X-Forwarded-Proto` under the rule the configured origin is held to (**static-analysis**: its tests). `cpe-core` is
  framework-free: that its `BUILD.bazel` names no web framework, Maud or database crate is **static-analysis**
  (`check-capability-deps.sh`, the `core` role), and the incubator's `just cpe crate-deps-check` checks it at
  each pin move.
  The markup `cpe-components` renders is pinned by its snapshot tests (**static-analysis**); that a
  stylesheet in `components/style/` still matches that markup is **review**, with no browser check here.
  A third `.record` variant (`record--reader`, `record--viewer`, `record--document`) joins every
  `.record:not(…)` list in `grid.css`, `media.css` and `record.css`, or it is laid out as a plain record
  (**review**). A resource's PDF reaches the browser by URL, framed from sipi's `/file` route in the
  browser's own viewer: CPE ships no PDF viewer and no document's bytes pass through it (**review**).
  `sync-store` also runs
  `contract::violations` on every snapshot it serves, so a new contract invariant can take a
  project offline. No code of `cpe-ports`, `sync` or `media` gives a curation key a meaning: a key's
  rules belong to the project's KDL and hook (ADR-0012; **review**). Every bytes-port adapter applies
  `is_shortcode` and `is_file_name` before it touches storage (**static-analysis** for the two adapters there
  are, by the tests of `FakeDepositedFiles` and of `media-store`; **review** for a new one: `cpe-ports` has
  no shared conformance check for the bytes port, as `contract::violations` is for the snapshot port).
  No port pre-filters for the anonymous consumer: in the target the store keeps each row's rights and every
  handler filters on them with ADR-0013's decision, not yet in code; no asset's bytes reach the store; until `media` serves assets at request time, `cpe-server` reads a
  project's `assets/` from its folder at activation and serves them from memory, the one interim exception
  (ADR-0007; **review**). CPE re-activates when `sync`'s port announces change (`cpe-server`'s `follow.rs`,
  thread `cpe-reactivate`, the one place that holds a re-activation back: `activation::held_back_by`), and
  grows no endpoint for it; not yet in code, it re-activates every project, not the one named (ADR-0012, DEV-7989; **review**).
  Some tests read committed files past a crate's interface by relative path: `cpe-store-build`'s
  `test_tolerance_is_the_one_the_engine_checks_a_store_with` reads `cpe-core`'s `validate.rs` source to
  hold its `TOLERANCE` to `ANNOTATION_TOLERANCE`, its integration tests read
  `areas/access/media/data/0803/20261007T000000Z-00000000/config.kdl` and `curation.csv` and
  `docs/src/cpe/config-language.md`, and they and `cpe-server`'s `activation` and `base_tests` read the
  committed `areas/access/sync/data/` (and `cpe-server`'s `areas/access/media/data/`) from a
  `copy_to_directory`, since the readers refuse the symlinks runfiles are. A move of any of these files breaks
  those tests, not a build (**static-analysis**, by the failing test).
- **Durable state:** a read model behind its port against `sync` (`ArchiveProjection`) and its bytes port
  against `media` (`DepositedFiles`),
  single writer CPE, rebuilt from empty from what the ports serve (ADR-0008, ADR-0012;
  the schema and the queries are in `cpe-store` and what builds a store from a snapshot in `cpe-store-build`).
  The store is built at every start and re-activation and kept nowhere: `cpe-server`'s `Cpe::activate` builds each project's in
  memory, **single writer** that call and `Cpe::follow`'s re-activations (in `cpe-server`'s tests, `Cpe::from_sql_folders` in their place), and nothing is written to disk. `projects/incunabula/` is
  committed code and documents (`SHORTCODE`, `assets/` and the four documents about its data), **single writer**
  the project's developers (**review**); the process reads it at activation and never writes it. Its
  configuration, narrative and curation are `media`'s (areas/access/media). `cpe-ports`, `cpe-core`,
  `cpe-components` and `cpe-store-build` hold none; `cpe-web`'s `Project` holds a project's store in memory, and `cpe-server` keeps the loaded projects until the next activation replaces them.
- **Fingerprint:** `f84cd3a5e940`

### areas/access/datei

- **Paths:** `:(glob)areas/access/datei/**` — `ports/` (crate `datei-ports`, and `datei-ports-fake` with the
  port's contract check under `fake/`), `core/` (`datei-core`, and `datei-core-testing`), `store/`
  (`datei-store`), `store-build/` (`datei-store-build`, the Rebuild, and `datei-store-build-testing`), `web/`
  (`datei-web`), `server/` (`datei-server`, its `reproduction` variant and the `tei_compare` binary),
  `CONTEXT.md` and `CLAUDE.md`
- **Purpose:** DaTEI, the Access Area's third capability (ADR-0009): a hypermedia server presenting
  TEI-based digital editions, one project per route prefix, used instead of a CPE presentation where
  an edition project wants a custom one. Its store is a derived read model (ADR-0008), one SQLite file per
  project under `DATEI_READ_MODEL_DIR`, rebuilt from empty at activation, after the bind, and again for each
  project `media` announces, after its served model is dropped, from the files its port
  serves, the project's `datei.toml` Configuration among them. It stores no rights and filters on none, a
  deviation from ADR-0008, ADR-0012 and ADR-0013 that ADR-0009 records. Its projects: eHKKA (083C) and
  MSSL (086A). Mounted by `access-server` at `DATEI_BASE` (`/datei`): a project's pages under
  `/datei/<shortcode>`, its Theme at `/datei/<shortcode>/theme.css` and `logo.svg`, static files, fonts and the
  image viewer's files under `/datei/_static/`, no overview at `/datei/`; it keeps its own CSS.
- **Key entities:** `DateiFiles`, `ChangeListener`, `FileSource`, `ProjectNames`, `PortError`, `LogicalPath`,
  `Shortcode` (`datei-ports`); `contract::check`, `contract::check_names`, `FakeDateiFiles` with `announce`,
  `Unannounced` (`datei-ports-fake`);
  `rebuild`, `rebuild_with`, `RebuildError` (`datei-store-build`); `ReadModel` with
  `delete_file_when_dropped`, `IrDb` (`datei-store`);
  `Datei::{new, base, router, activate}`, `DateiConfig::from_env`, `DateiConfig::retry_after`, `Base`,
  `ServeState`, `Discovery`, `ProjectState`, `Standing`, `Activation`, `BuildOutcome`, `follow::run`,
  `Announcements`, `serve_router`, `route_patterns`, `Faults` (`datei-server`); (design vocabulary,
  `CONTEXT.md`) Presenter, Rebuild, Read model, Rebuild marker, Announcement, Withdrawn, Configuration, Theme, Edition file, Driving
  file, Table of contents, Image map, Image table, Governed range, Preview, Writable handle; `ir::image_map`, `ir::image_table`
  (`datei-core`: the image map's format), `ir::image_resolve` (`datei-store-build`: binds the images and their governed ranges),
  `ir::image_query` (`BoundImage` in `datei-core`; the reads in `datei-store`: a unit's and a node's images,
  `images_for_nodes` for a painting's nodes, `image_by_route_key` for a Trigger route), `ir::image_viewer`
  (`datei-store`: a View's Image pane and Modal viewers, `view.image_viewers`), `viewer::iiif_image`
  (`datei-core`: Image links and Triggers, `TriggerContext`), `ir::nav_prepared::UNIT_ROUTE_MARK` (where a
  painted Trigger takes its Trigger route, filled per request), `viewer::iiif_image_viewer` and
  `presenter::image_viewers` (`datei-web`: the viewers in the chrome); `config::realisation` (`datei-core`: the
  `[[realisation]]` types, `RealisationName`, `LevelName`, `LevelSelector`, `Place`), `processing::realisation`
  (`datei-core`: level derivation, place matching, findings, the levels diplomatic search finds, and
  `select_levels` / `active_option` / `SelectedLevels`, the one rule for a toggle's active option and a
  request's selected levels), `prefix::LEVEL_ATTR_PREFIX` (the `data-datei-level-{realisation}` stamp), `processing::substitution` (`datei-core`: `RealisationRender`, built once per request, prints a
  substituting realisation's selected form; `KEPT_ELEMENTS` decides which nested elements survive; DaTEI's own
  attributes travel in `RenderEvent::Open::datei_attrs`, never as TEI `data-*`; `host_of` / `Hosted` tell the
  landing which place element a hit's text belongs to when the page does not display it as text),
  `processing::realisation`'s `hiding` (the one predicate for a form the selected levels hide) and its routing
  (`route_of` turns a declared place into its pair, optional or value route; `form_target`, `optional_target`,
  `value_route`: which forms and values each search token sequence reads, shared by the search walker,
  `TextRules::role` and snippets; `reaches_a_form`: whether a view's prepared tables must be painted live), `search_query::landing` (`LandingQuery`:
  marks at the request's levels) and `CarriedQuery::realisation_for` (`datei-web`: the request's
  `RealisationRender`, which `for_view` and the landing share), `processing::hidden_forms`
  (`datei-core`: the forms the selected levels do not display and the load-time gaps merged around them),
  `RealisationReport` (`datei-store`) and `ApplyReport` (`datei-store-build`: what `apply_config` returns), and
  (vocabulary) Realisation, Level, Substitution; `ir::convert_config` (`datei-store-build`: lifts an older
  Configuration format to the current one); `tei_default_declaration` (`datei-core`, from
  `core/resources/realisation-tei-default.toml`: the declaration search uses when a project stores none),
  `ir::search_strings::walk` (`datei-store`: routes each form to the source or normalised token sequence by its
  realisation's diplomatic levels), `TextRules` (`datei-core`: the profile and declaration the search readers
  share), and the `src_norm` / `src_norm_case` columns of the search tables (the normalised forms of the source
  sequence, read by normalised search beside `norm`)
- **Public interface:** to `access-server` only, `datei-server`'s `DateiConfig`, `Datei` and `Base`: its router
  (nested at `Datei::base()`; every path under the base is DaTEI's, a project not ready answers 503 with
  `Retry-After`, an unknown one 404 `no-store`, a Hidden one `X-Robots-Tag` on every answer under its
  prefix) and `Datei::activate`, run once on the blocking pool with the two ports and the shutdown flag: it
  subscribes to the files port, builds every project, then follows the port's announcements on the same
  thread and returns only once the flag is set or the port drops its listener; the follow's rules (withdraw,
  keep, retry once after `DateiConfig::retry_after`) are in `docs/src/datei/operations.md`.
  `datei-ports` is not an interface DaTEI offers but the two ports it consumes: `DateiFiles` (`projects()`,
  `project(shortcode)` pinning a `FileSource` with `layout()`, `configuration()`, `file(logical path)`, and
  `subscribe` for a `ChangeListener`),
  which areas/access/media implements, and `ProjectNames`, which areas/access/dpe's `dpe-store` implements.
  `DATEI_BASE` and `DATEI_READ_MODEL_DIR` are read by `DateiConfig::from_env`, which takes the hidden set and
  `retry_after` from the host.
- **Local-context kit:** `areas/access/datei/CLAUDE.md`, `areas/access/datei/CONTEXT.md`,
  `docs/adr/0009-datei-joins-the-access-area-as-its-third-capability.md`, `areas/access/datei/ports/src/lib.rs`,
  `areas/access/datei/server/src/activation.rs`, `areas/access/datei/server/src/serve.rs`,
  `areas/access/datei/store/src/ir/readonly.rs`. The kit is at its seven-file budget; the next reads are
  `areas/access/datei/server/src/follow.rs` (following announcements), `areas/access/datei/server/src/lib.rs`
  (the facade) and
  `areas/access/datei/store-build/src/rebuild.rs` (the Rebuild); for realisations, levels and substitution,
  `areas/access/datei/core/src/processing/realisation.rs` and `areas/access/datei/core/src/processing/substitution.rs`
- **Depends on:** shared/names (`datei-ports`: the shortcode and file-name rules), shared/datastar
  (`datei-web`), shared/image-viewer (`datei-server`: it serves the viewer's files under `_static/image-viewer/`;
  `datei-store`: it reads a configured viewer's options as `ViewerOptions`; `datei-web`: it renders a view's image pane and modal viewers); areas/access/cpe for data only (`datei-server` embeds `//areas/access/cpe:datastar_js`, the one
  vendored Datastar script); areas/deposit/vre-bridge for data only (`datei-store-build`'s test
  `keller_shipped_config` reads the exported `inputs/083C/datei.toml`, Keller's shipped Configuration); never DPE's, `sync`'s or `media`'s crates, never Chischtli. Third-party: axum,
  tokio, maud, rusqlite and deadpool-sqlite, quick-xml, roxmltree, toml / toml_edit, lightningcss,
  parcel_selectors, cel, fst and levenshtein_automata, icu_collator, regex, sha2, serde / serde_json,
  thiserror, tracing; `datei-server`'s `reproduction` variant also tower and ureq
- **Used by:** areas/access/server (`datei-server`, and `datei-ports` to hand over the adapters; its tests and
  its `testonly` package `//areas/access/server/testing` also `datei-core-testing`, `datei-store-build-testing`
  and `datei-ports-fake`); areas/access/media
  (`media-store` implements `DateiFiles`; its tests run `datei-ports-fake`'s contract); areas/access/dpe
  (`dpe-store` implements `ProjectNames`; its tests run `check_names`)
- **Boundary rules:**
  - Only `access-server` sees `datei-server`; `media-store` and `dpe-store` reach DaTEI through `datei-ports`
    and `datei-ports-fake` alone; `datei-core`, `datei-store` and `datei-web` are private to the capability
    (**structure**: Bazel `visibility`, ADR-0009).
  - The read model is fed by the port only, the Configuration included: no filesystem call in `datei-ports`,
    `datei-core` or `datei-store-build` outside test code, and nothing under `areas/access/datei/` is a
    project's Configuration or Edition file (**static-analysis**: `check-datei-no-fs.sh` in `just check`;
    ADR-0012).
  - `datei-web` holds views only, on no web framework or database crate (**static-analysis**:
    `check-capability-deps.sh`).
  - The Rebuild is from empty and deterministic (**static-analysis**: `datei-store-build`'s test that rebuilds
    twice against `datei_ports_fake` and compares); an adapter of either port passes the contract in
    `datei_ports_fake` (**static-analysis**: `media-store`'s and `dpe-store`'s tests).
  - The Presenter never writes the read model; a project fails alone, before, during or after its build
    (ADR-0007; **static-analysis**: `datei-server`'s activation tests, panics included).
  - One build at a time: start-up and the follow run on the one thread `activate` runs on, and an announced
    project's served model is dropped before its build, so disk holds one model per project; a model's file is deleted only by its `ReadModel`'s
    file guard, once its last holder drops it, so no pool opens a file whose content changed
    (**static-analysis**: `datei-server`'s activation tests and `datei-store`'s `readonly` tests; **review**).
  - It filters on no rights until `media`'s port serves the rights the VRE bridge records (ADR-0009's
    deviation; **review**).
  - Image data lives in the image-map tables, written and dropped only in `datei-store-build` (`ir::image_map`'s
    `load` and `clear`, and the configuration apply's wipe), and in the derived `image` and `image_anchor`,
    written only by `ir::image_resolve`, never on `nodes` or `attributes`; DaTEI stores
    resolved IIIF addresses, serves no image and requests nothing over the network for one at build or render
    time (ADR-0012; **review**).
  - `image_anchor.number`, which names an unlabelled image, is set only by `ir::image_resolve::number_anchors`,
    after each resolve write and when `ir::image_map::clear` removes a map (**static-analysis**:
    `datei-store-build`'s `image_resolve` numbering test). Whatever shows an image names it by
    `BoundImage::name` and shows only those `BoundImage::is_https` keeps (**review**).
  - A view's viewers (`view.image_viewers`) and the project's viewer options (`project_meta.image_viewer_json`)
    are written only through `ir::image_viewer::validate_image_viewers` (the view-config set, the
    configuration apply and `ir::image_viewer::set_project_options`) and the configuration apply's wipe
    (**review**). Every writer validates the options as `shared-image-viewer`'s `ViewerOptions`, which
    `datei-store` only reads (**review**). A viewer is never in the edition's grid or a table: the chrome
    renders it (**review**).
  - A project's realisation declaration is stored only in `project_meta.realisations_json`, written only by
    `IrDbWrites::set_realisations_in_conn` from the configuration apply and cleared by its wipe. Configuration
    and view code read it through `get_realisations_in_conn`; everything that indexes or queries search reads
    `get_search_realisations_in_conn`, which falls back to `tei_default_declaration` when none is stored, and
    the search fingerprint covers that declaration (**review**). Views
    (`view.realisation`) and toggle options (`levels`) name realisations and levels only, and are checked
    against the declaration on the view-config set and in `validate_definitions` (**review**).
  - Whether a form is hidden is decided by `processing::realisation`'s `hiding` and which value replaces an
    element's text by one lookup in `processing::substitution`; the painters and the landing share both
    (parity tests in `datei-core`). Landing marks take the request's `RealisationRender` from
    `CarriedQuery::realisation_for`; snippets read no view levels and show the token sequence that matched,
    through the same routing the search walker uses (**review**).
  - Substitution and spacing around forms not displayed are decided in one step,
    `RealisationRender::apply_displayed`, and every painter (unit text, popover slots,
    table cells, the file-driven grid) takes the request's `RealisationRender` from the carried query; a view that
    substitutes a reachable non-`text` level has its tables painted live, and the declaration is part of the
    prepared navigation's fingerprint (**review**).
  - DaTEI's router compresses nothing and sets no baseline headers: `access-server` does both (**review**;
    `access-server`'s tests pin the answers through the host).
  - The TOC panel (`web/src/viewer`, `serve/panel_filter.rs`) and the finder (`presenter/finder`,
    `serve/finder.rs`) do not name each other's modules and share only
    `ir::search_strings::TextFolder`; they meet only in the reading page shell and in `carried_find`
    (**static-analysis**: `datei-server`'s `toc_finder_self_contained`).
  - TEI P5 is a reference, never a gate: an edition that departs from it or extends it loads and renders as encoded,
    and nothing requires a TEI file (**static-analysis** for foreign and undefined elements: `datei-core`'s
    `foreign_namespace_emits_tei_x_prefix_and_data_ns` and `an_element_tei_does_not_define_is_mixed`; **review** for
    the rest; `areas/access/datei/CONTEXT.md`, "TEI is a reference, never a gate").
  - DaTEI renders, it does not interpret: every element and attribute is carried over (`tei-{name}`, `data-{name}`),
    and none has a fixed effect beyond defaults the Configuration can override (**static-analysis** for carrying over:
    `datei-server`'s `render_full_file_via_per_file_chunk_emits_tei_and_data_attrs`; **review** for the rest;
    `areas/access/datei/CONTEXT.md`, "DaTEI renders, it does not interpret").
  - A default the TEI signals (a content model, `xml:space`) is always overridable by the Configuration
    (**static-analysis**: `datei-store-build`'s `a_content_model_override_replaces_the_tables` and
    `with_the_switch_off_xml_space_is_an_ordinary_attribute`; **review** for the rest).
  - A feature holds for any edition's TEI, extended or not, at any scale; a need of one edition is that edition's Configuration
    (**review**; `docs/src/datei/corpus-shape.md`).
  - A report is a DaTEI defect only when it reproduces with correctly encoded TEI and the default configuration;
    an expected row of a golden test is part of its commitment, so changing one is no test fix (**review**;
    `areas/access/datei/CONTEXT.md`, "A defect reproduces with correct TEI and the default configuration").
  - Load spaces an edition by TEI P5 §1.3.1.1.6 (**static-analysis**: `datei-store-build`'s
    `whitespace_follows_tei`; `areas/access/datei/CONTEXT.md`, "Whitespace follows TEI").
- **Durable state:** one served read model per project, `<DATEI_READ_MODEL_DIR>/<SC>.<n>.sqlite`, `n` counting
  the process's builds, single writer the Rebuild (built as `<SC>.building.sqlite` and renamed into place;
  `datei-store` only finishes it), disposable and rebuilt from empty at every start and on each announcement
  (ADR-0008, ADR-0009); a replaced model's file is deleted by its `ReadModel`'s file guard once its last holder
  drops it, and start-up deletes every model left. Beside it the project's Rebuild marker `<SC>.rebuilding`,
  single writer `datei-server`'s activation, which survives a restart only when a build was interrupted and is
  cleared by an operator deleting it. Nothing committed.
- **Fingerprint:** `5d06548a0bd4`

### areas/access/sync

- **Paths:** `:(glob)areas/access/sync/**` — today `store/` (crate `sync-store`), `data/` (the
  committed fixture of project 0803 in the stand-in layout, `0803/.ready` and
  `0803/20261007T000000Z-00000000/snapshot.nq`, the test oracle `0803-arks.txt` and their `PROVENANCE`, the
  `//areas/access/sync:data` filegroup) and `CONTEXT.md`
- **Purpose:** The Access Area's `sync` capability: the single writer of the archive projection
  and the single consumer of the archive's projection stream, rebuilding the projection from
  snapshot plus replay (ADR-0003, ADR-0008); the first Access-Area capability without a screen
  (ADR-0007). It exists at its minimum (DEV-7399): `sync-store` serves the Interim snapshot of
  each project whose Ready token exists in the `sync` stand-in subtree, from the generation the token names,
  behind CPE's port, with no Chischtli, replay or bus; `access-server` constructs it over `SYNC_DATA_DIR` and
  hands it to CPE's activation. The stand-in subtree, which the VRE bridge writes, stands in for the
  projection stream (ADR-0012, `areas/deposit/ADR-0005`); the committed fixture holds project 0803 (Incunabula)
  in its layout, for the tests and a run from the checkout; it is `testonly`, so no release image carries it (only
  the `testonly` `image_preview` does). It
  serves no curation: a project's curation is a deposited file, which `media` serves (ADR-0012). Annotations (Regions, LinkObjs) are served as resources
  with their geometry and color verbatim. Each resource's data ARK is derived from its IRI with
  dsp-api's algorithm (`ark.rs`), not read from the file, until DAO carries it; the incubator's
  ARKs for 0803 are committed as `data/0803-arks.txt` and pinned by the committed-file tests.
  The snapshot is interim-DAO N-Quads in an interim format version
  `shared-stand-in`'s `READABLE_INTERIM_FORMAT_VERSIONS` lists
  (ADR-0007, `areas/deposit/vre-bridge/lift/FORMAT.md`), read with a strict `oxttl` parse. DPE keeps reading its corpus
  directly; moving it onto `sync` is its own decision.
- **Key entities:** `LiveArchiveProjection` (`with_poll_interval`), `read_snapshot`, `DEFAULT_POLL_INTERVAL`
  (re-exported from `shared-stand-in`), `SnapshotError`, `InvalidFact`,
  `ArkError` (in `sync-store`; a resource IRI with no data ARK is `InvalidFact::NoDataArk`);
  (design vocabulary) Projection (`chischtli/CONTEXT.md`), Data product
  (`areas/archive/CONTEXT.md`)
- **Public interface:** nothing to a browser. The `Live<Port>` adapters for the ports it
  implements: today `LiveArchiveProjection` for CPE's `ArchiveProjection` (`new(root)`; `with_poll_interval(Duration)`,
  floored at 10 ms; the port's `snapshot`, `provenance`, `subscribe` and `location_present`, the last telling a
  removed project from a lost mount; `DEFAULT_POLL_INTERVAL`, 30 s, which `access-server`'s `SYNC_POLL_SECS`
  overrides); later DPE's own port
  when DPE moves onto `sync`, and the query ports the SPARQL endpoint reads through. Besides the adapter,
  `read_snapshot` maps a snapshot a reader streams, under the rules on a snapshot's content but with no Ready
  token, for a host that keeps its snapshots elsewhere. Such a host builds this tree outside this repository;
  nothing here calls it.
- **Local-context kit:** `areas/access/sync/CONTEXT.md`, `areas/access/sync/data/PROVENANCE`
  (the fixture's producer and its hand-written token), `areas/access/sync/store/src/lib.rs`,
  `areas/access/sync/store/src/ark.rs` (the one derivation of the data ARK),
  `areas/access/sync/store/src/vocab.rs` (the format's IRIs), `shared/stand-in/src/lib.rs` (the token),
  `shared/stand-in/src/poll.rs` (the Ready-token poll),
  `areas/deposit/vre-bridge/lift/FORMAT.md` (the interim format),
  `docs/adr/0012-build-time-inputs-come-through-two-channels-one-consumer-each.md`,
  `docs/adr/0013-authorisation-is-decided-centrally-and-enforced-locally.md`,
  `areas/access/cpe/ports/src/lib.rs` (the port it implements),
  `areas/access/cpe/ports/src/contract.rs` (the contract its output must pass),
  `docs/adr/0007-cpe-joins-the-access-area-as-its-second-capability.md`,
  `chischtli/CONTEXT.md`, `areas/archive/CONTEXT.md`, `docs/adr/0003-one-modulith-per-area.md`,
  `docs/adr/0008-a-reading-capability-may-keep-a-derived-read-model.md`,
  `areas/access/server/src/serve.rs` (where its adapters are constructed); still over its seven-file budget, as
  `## Conventions` records
- **Depends on:** areas/access/cpe (`cpe-ports` only, to implement `ArchiveProjection`: the one
  permitted capability-to-capability edge, ADR-0003); chischtli (planned; not in the minimum);
  shared/metadata (expected). Never CPE's or DPE's domain, store or web crates. Third-party:
  `oxttl` (the strict N-Quads parser) and `oxrdf` (its terms), with no triplestore at the
  minimum; `thiserror`, `tracing`; `tempfile` and areas/access/media's committed data in tests only; shared/stand-in (the layout, the
  Ready token and the Ready-token poll) and shared/names (`is_shortcode`)
- **Used by:** areas/access/cpe (through `cpe-ports`; CPE's store is rebuilt from what `sync`
  serves, ADR-0008; the tests of `cpe-store-build` and of `cpe-server` link `sync_store_for_tests`, a `testonly`
  library over the same sources, and read the `data` filegroup through a `copy_to_directory`, ADR-0008);
  areas/access/server (constructs `LiveArchiveProjection` over `SYNC_DATA_DIR` and hands it to `Cpe::follow`; the only target `sync_store` grants;
  its tests and the `testonly` preview image read the `data` filegroup); later
  areas/access/dpe and the SPARQL endpoint, each through its own port
- **Boundary rules:** single writer of every projection graph and single consumer of the
  projection stream (ADR-0003, ADR-0008: the Access bucket is `media`'s channel, and `sync`
  never reads it); serves every resource with its rights attached and never pre-filters for a consumer (ADR-0012, ADR-0013;
  **review**; not yet in code, the port carries no rights); announces a project's new sequence through the port, and until the stream exists owns the
  Ready-token poll that makes its adapter announce (ADR-0012; `sync-store` runs `shared-stand-in`'s
  `ReadyTokenPoll`, a thread that `subscribe` starts and dropping the adapter stops); serves a project's provenance from its token; maps its
  data to each consumer's DTOs, archive-shaped, and holds no presentation remodelling (ADR-0007's guardrail);
  it serves no deposited file, a project's curation included (ADR-0012; **review**); readers reach the projection only through the
  ports it implements, never by opening its store; a reader's tests may build `sync-store`'s adapter,
  through `sync_store_for_tests` (`testonly`, granted to `cpe-server` and `cpe-store-build` only), and read
  through the port it implements (ADR-0008; the grant is **structure**, `visibility`; that the tests read
  through the port is **review**); only the composition root links `sync_store` (**structure**: it grants
  `//areas/access/server` alone); `sync-store` depends on `cpe-ports` and on no other CPE or DPE crate
  (**structure**: `cpe_ports` lists `sync/store` in its `visibility`, and no other CPE or DPE target grants it). A
  project whose token sits beside the bridge's replacement record `.replaced` is served as usual; `sync-store`
  never reads the record (**static-analysis**: `snapshot_tests.rs`). A file
  that breaks a fact the port serves is refused whole, never served in part (**static-analysis**:
  `sync-store`'s tests), and so is
  one whose mapped snapshot fails `cpe_ports::contract::violations`, run on every call; the
  contract's cross-fact rules (inverted date, cycles, sibling positions) live only there, never
  in the mapping (**review**; the crate doc in `lib.rs` says where a check goes). A link to an IRI
  outside the file is omitted, but an annotation target that is not a resource of the file is
  refused (`InvalidFact::UnknownTarget`). A project is known exactly when its Ready token exists; a refused
  shortcode is `UnknownProject` before the file system is touched, and a broken token, an unread format
  version, a missing generation or a symlink at or below the generation directory is `Unavailable`
  (**static-analysis**: `sync-store`'s tests). It never writes the subtree and uses no file-notification crate,
  since the subtree may be NFS (**static-analysis**: `check-capability-deps.sh` bans `notify` and `inotify`
  crates in a `store` role; writing, **review**; not yet in code: a `just check` grep for write calls, not
  scheduled). The tests of `sync-store` read `media`'s committed data too, to hold the two fixture tokens to
  equal provenance (`//areas/access/media:data` grants `sync/store`).
- **Durable state:** the archive projection, **single writer** `sync`; disposable, rebuilt from
  snapshot plus replay, never repaired in place (target design). Today the `sync` stand-in subtree: one directory per project with
  its Ready token and its generations, **single writer** the VRE bridge (`areas/deposit/ADR-0005`), mounted read-only
  into `access-server` by the deployment; `sync-store` only reads it, on every call, and holds nothing in between but the poll's
  last-seen tokens, in memory. The committed
  fixture under `areas/access/sync/data/` is in that layout: its `snapshot.nq` was written by `dao-lift` on a
  VRE dump and committed unedited, its token by hand (**review**). The test oracle `0803-arks.txt`, **single writer**
  the extraction `PROVENANCE` gives over the incubator's `data.sql`, never generated from `ark.rs`
  (**review**), is read only by the committed-file tests.
- **Fingerprint:** `dcd8ae5ce5b2`

### areas/access/media

- **Paths:** `:(glob)areas/access/media/**` — today `store/` (crate `media-store`), `data/` (the committed
  fixture in the stand-in layout: one directory per project shortcode, `0803/` so far, with its Ready token
  and one generation, and its `PROVENANCE`), the package's
  `BUILD.bazel` (the `data` filegroup) and `CONTEXT.md`
- **Purpose:** The Access Area's `media` capability (`vitrinli/CONTEXT.md`): serves archive-made
  Service Files, whole or rendered through Vitrinli, and owns the tables that say what is servable
  and where; the Access bucket's only consumer, as `sync` is the projection stream's (ADR-0003). It
  implements the bytes ports through which CPE and DaTEI read a project's deposited files at build time
  (its configuration, curation and narrative; an edition's TEI, ODD, CSS, driving files, tables of
  contents, image maps and image tables), serving every file with its rights attached (not yet in code); an
  asset (an image, a download) is served at request time, through Vitrinli, after the authorisation check,
  which applies ADR-0013's decision, except DaTEI's images, which the browser fetches from their own IIIF
  hosts (ADR-0012). It exists at its minimum
  (ADR-0009, DEV-7512): `media-store` serves CPE's bytes port from the `media` stand-in subtree,
  `MEDIA_DATA_DIR` (default the committed fixture `areas/access/media/data`): a project known by its Ready
  token, its files read from the generation the token names. It serves DaTEI's port `DateiFiles` from the same
  subtree (`LiveDateiFiles`): it lists the projects whose current generation holds `datei.toml`, pins a
  project's generation and its `file-manifest.json` at `project()`, and maps each of DaTEI's Logical paths to
  its Stored name through that manifest; on `subscribe` it runs its own Ready-token poll and announces each
  project whose token changed. The Access bucket will later stand behind both ports. Not built:
  Vitrinli, the tables, the routes (so CPE serves a project's `assets/` from its folder until then).
- **Key entities:** `LiveDepositedFiles` (in `media-store`, CPE's `DepositedFiles` over the stand-in
  directory, its provenance the Ready token's); `LiveDateiFiles` (in `media-store`, DaTEI's `DateiFiles` over
  the same directory, through the File manifest, a term `areas/access/datei/CONTEXT.md` defines with Stored
  name); (design vocabulary) Stand-in directory, Anonymous consumer (`areas/access/media/CONTEXT.md`),
  Media capability, Access bucket, Byte source, Authorisation check (Vitrinli's traits)
- **Public interface:** nothing to a browser yet. `media-store`'s `LiveDepositedFiles` for CPE's bytes
  port and `LiveDateiFiles` (`with_poll_interval`; `DEFAULT_POLL_INTERVAL` re-exported from `shared-stand-in`) for DaTEI's; planned: its routes for Service Files (the IIIF and download surface
  that CPE's IIIF URLs and DPE's record files will resolve to).
- **Local-context kit:** `areas/access/media/CONTEXT.md`, `areas/access/media/store/src/lib.rs`,
  `areas/access/media/data/PROVENANCE`, `areas/deposit/vre-bridge/inputs/PROVENANCE` (the fixture's authoritative
  copy), `shared/stand-in/src/lib.rs` (the token), `areas/access/cpe/ports/src/lib.rs` (the port it implements),
  `vitrinli/CONTEXT.md`, `areas/access/datei/CONTEXT.md` and `areas/access/cpe/CONTEXT.md` (its consumers),
  `docs/adr/0012-build-time-inputs-come-through-two-channels-one-consumer-each.md`,
  `docs/adr/0013-authorisation-is-decided-centrally-and-enforced-locally.md`,
  `docs/adr/0009-datei-joins-the-access-area-as-its-third-capability.md`,
  `docs/adr/0003-one-modulith-per-area.md`, `areas/archive/CONTEXT.md` (where Service Files come
  from), `CONTEXT.md` (the file vocabulary under Shared), `areas/access/server/src/serve.rs`
- **Depends on:** areas/access/cpe (`cpe-ports` only, to implement `DepositedFiles`) and areas/access/datei
  (`datei-ports` only, to implement `DateiFiles`): the one permitted capability-to-capability edge, ADR-0003;
  shared/names (`is_shortcode`, `is_file_name`); shared/stand-in (the layout and the Ready token); third-party
  `tracing`, serde / serde_json (the manifest); planned: vitrinli and shared/telemetry (ADR-0002). Never `sync`'s store, never Chischtli, never a
  sibling's domain or web crate
- **Used by:** areas/access/cpe (through `DepositedFiles` in `cpe-ports`; `cpe-server`'s tests link
  `media_store_for_tests`, a `testonly` library, and read the committed data through the `//areas/access/media:data`
  filegroup, which `cpe-store-build` and `sync-store`'s tests also read); areas/access/datei (through
  `DateiFiles` in `datei-ports`; `datei-server` is granted `media_store_for_tests`); areas/access/server (links
  `media_store`, the only target it grants, constructs `LiveDepositedFiles` and `LiveDateiFiles` over
  `MEDIA_DATA_DIR` and hands them to `Cpe::follow` and `Datei::activate`); expected later: areas/access/cpe and
  areas/access/dpe for IIIF and downloads
- **Boundary rules:** reads only the Access bucket, and until it exists only the directory
  `MEDIA_DATA_DIR` names (its committed `data/` by default); never the sealed store, Preservation Files or Originals; never derives, because the archive
  already did; implements consumer-declared ports beside its data and never serves a consumer's shape
  (`vitrinli/CONTEXT.md` → Boundary commitments; **review**). `media-store` depends on `cpe-ports` and `datei-ports` and on no
  `sync` or other sibling crate (**structure**: no other sibling target grants it). Only the composition root
  links `media_store` (**structure**: it grants `//areas/access/server` alone); another capability sees only
  `media_store_for_tests`, `testonly` and granted to `cpe-server` and `datei-server` alone, so a reader names it in its tests
  only (ADR-0008, ADR-0012). The `data` filegroup is visible to `cpe-server`, `cpe-store-build`,
  `sync-store` and `access-server` only, and `testonly`, so no release image carries it, only the `testonly` `image_preview` (**structure**). A caller's shortcode and name reach the file system
  only after `is_shortcode` and `is_file_name` accept them; a project is known exactly when its Ready token
  exists, only files of the generation it names are served, the token never (the bridge's replacement record
  `.replaced` beside it is ignored), and no component at or below the
  generation directory may be a symbolic link; a broken token or a missing or linked generation is
  `Unavailable`, never `UnknownProject` (**static-analysis**: `media-store`'s tests). DaTEI's adapter reads a
  file only through the generation's File manifest, which it refuses whole when it does not parse, is of another
  format or version, gives a key twice, gives one Stored name to two resources or to an entry without IRI (a
  shipped input) and another key, or has an `iiif` entry without IRI; it answers a path the manifest lacks
  `NotFound` and an `iiif` entry where a file is expected `Unavailable`, each naming the path; a source stays on the generation it pinned at `project()`
  (**static-analysis**: `media-store`'s tests, `datei_ports_fake`'s contract among them). It never writes the
  subtree and uses no file-notification crate (**static-analysis**: `check-capability-deps.sh`; writing,
  **review**; not yet in code: a `just check` grep for write calls, not scheduled). It is the Access bucket's only consumer and never reads
  the projection stream (ADR-0003); a bytes port serves every file with its rights attached and never
  pre-filters (DaTEI's serves none, ADR-0009); change reaches a reader only through its port, which
  `media` announces, and until the bucket exists `media` owns the Ready-token poll (a poll of each project's
  Ready token in its subtree, triggered by the VRE bridge) that makes its adapter announce; a reader grows no
  endpoint of its own (ADR-0012; **review**). `LiveDateiFiles` announces on DaTEI's port from `media-store`'s
  own `shared_stand_in::ReadyTokenPoll`. Not yet in code: CPE's bytes port has no subscription, so a change
  under `MEDIA_DATA_DIR` reaches CPE only with a replaced `sync` token. Not yet in code: rights on the
  port (not scheduled).
- **Durable state:** the tables that say what is servable and where, **single writer** `media`
  (target design). Until the Access bucket: the `media` stand-in subtree, one directory per project with its
  Ready token and its generations, **single writer** the VRE bridge (ADR-0012, `areas/deposit/ADR-0005`), mounted
  read-only into `access-server` by the deployment. The committed fixture `areas/access/media/data/` is in that layout
  (`0803/.ready`, `0803/20261007T000000Z-00000000/` with `config.kdl`, `curation.csv` and `narrative/`), text in
  plain git, images not committed (ADR-0009, ADR-0012, DEV-7512). The generation's files are a copy of the
  bridge's shipped inputs, `areas/deposit/vre-bridge/inputs/0803/`, the one authoritative copy of a project's
  curation, narrative and configuration (`areas/deposit/ADR-0005`), with their provenance in
  `inputs/PROVENANCE`: **single writer** a person, hand-authored, edited there and never generated
  (**review**), then copied here in the same commit; `check-stand-in-fixture.sh`, run by `just check`, fails
  while the two differ by a byte or a file (**static-analysis**; ADR-0002). Since dsp-incubator#500 (DEV-7496)
  the curation file is the only curation of Incunabula; it reaches the incubator when it re-vendors
  (**review**). `media-store` reads it on every call and holds nothing in between; an edit to the curation
  file changes the committed-data tests of `cpe-store-build` in the same commit (**review**).
- **Fingerprint:** `a742478df403`

## Conventions

- **One-way top-level dependency direction:** `services → shared, mosaic, vitrinli, chischtli`;
  `shared-*`, `mosaic-*`, Vitrinli and Chischtli never import a service; a service never
  imports another service. *Enforcement:*
  **structure** for crate edges (Bazel `visibility`: no service target grants a `shared-*` or `mosaic-*`
  crate, and no grant crosses `areas/access` and `areas/deposit` except the corpus `filegroup`
  `//areas/access/dpe/server:corpus`) + **static-analysis** for hardcoded paths (`check-shared-paths.sh`:
  a path string is not a dependency edge) and for widening a target to `//visibility:public`
  (`check-capability-deps.sh`).
- **Areas are bounded contexts (ADR-0002):** the Deposit, Archive and Access Areas integrate
  over the wire, never by Rust import; each service is the sole reader and writer of its
  durable state; cross-area references are opaque identifiers (shortcode, ARK); share
  concepts (a `shared-*` crate), never shapes. Until the archive exists, two paths cross the areas: the
  editor's pull requests against `areas/access/dpe/server/data`, and the stand-in directory the VRE bridge
  writes and `access-server` reads by mount, its one writer the bridge (with the `just check` pin of the 0803
  `media` fixture). *Enforcement:* **structure** for "never by Rust import" (no `visibility` grant crosses
  areas, except the corpus `filegroup`) and for the stand-in directory's single writer (the writing code only
  in `vre-bridge-*`); the read-only mount is deployment-level; **review** for the rest.
- **One modulith per area (ADR-0003):** one binary per area, composed at `<area>/server` out of
  capabilities that own their tables, collaborate only through consumer-defined `ports` crates
  with `Live<Port>` adapters in the provider's store, reference each other by opaque id, and
  never span a transaction. The Access Area's root is `areas/access/server` (ADR-0003); the Deposit Area's is `areas/deposit/server` (`areas/deposit/ADR-0004`).
  *Enforcement:* **structure** for the crate edges inside the Deposit and Access Areas: each
  first-party target is private and lists its consumers in `visibility`, so a capability's crates
  reach only their own capability and `shared-*`, a `store` crate also another capability's `ports`,
  a `web` or `server` crate also the shell and `mosaic-tiles`, a `ports` crate
  `shared-*` alone, an `api-*` crate its capability's `core` and `shared-*` alone. A `ports` crate is
  visible to its named consumers and providers, not area-wide; `sync-store` and `media-store` grant
  only the composition root, and other capabilities' tests see their `testonly` variants (ADR-0008).
  **static-analysis** for the third-party bans per role (`check-capability-deps.sh`, `just check`,
  reading each role's `BUILD.bazel`: a `ports` crate on none, a `core` crate on no web framework,
  Maud or database crate, a `components` or `image-viewer` crate on no web framework or database
  crate (`shared/image-viewer` checked by name), a `web` crate beside a `server` crate and the shell on no web framework), since `@crates`
  targets are public. **review** for the rest.
- **Shared code lives under `shared/` as `shared-{role}`** the moment a second
  area, or a second capability of an area, depends on it (ADR-0002); the directory is what CI path filters, `bacon.toml` watch lists and
  directory-scoped `CLAUDE.md` files key on. One crate is there ahead of its second consumer:
  `shared-fair`, because ADR-0005 names the consumers to come. *Enforcement:* **review** (the
  rule), **static-analysis** (the path grep).
- **Crate naming:** `{service}-{role}`; the folder drops the prefix (`dpe/core` is `dpe-core`).
  *Enforcement:* **review**.
- **Composition root:** an area's `server` crate (`areas/<area>/server`) owns the CLI,
  observability and mounting; each capability owns its routes and config; the root depends on a
  capability's `server` crate, and on its `store` and `ports` crates only to construct and inject
  `Live<Port>` adapters (ADR-0003), or through the capability's `server` crate where the adapter answers
  from that capability's own state (`Dpe::project_names()` hands over `dpe-store`'s `ProjectNames`, and
  `dpe_store` grants `dpe-server` alone); never on its `core` or `api-*` crates, and on its `web`
  crate only when the capability has no `server` crate (the Deposit Area mounts `identity` and
  `editor` through their web facades, `areas/deposit/ADR-0004`; DPE and CPE keep theirs); views are
  `fn(...) -> Markup` in the `web` crate; the domain / contract crate has no framework
  dependency; the root depends on no crate of another area. *Enforcement:* **structure** for the root's dependencies
  (no `core` or `api-*` target grants a composition root, nor a `web` target beside a `server` crate), **static-analysis**
  for a `core` crate's framework ban (`check-capability-deps.sh`), **review** for the rest (DPE's views read the corpus
  handed to them through `RenderContext` rather than taking every value as an argument — a
  recorded exception).
- **Hypermedia, server-authoritative (ADR-0004):** server-rendered HTML with Datastar SSE
  fragments; no SPA, no WASM, no client-side state store, no BFF; a page's content and its
  links to other pages are in the first response; interaction may require JavaScript, and a
  write has no second, script-free rendering; every state-changing route is `POST`, with two
  exceptions in the Deposit Area: the session's idle touch (`areas/deposit/ADR-0004`) and the
  Google sign-in callback, which the provider reaches by redirect and which `state`, `nonce` and
  PKCE bind to the browser in place of `Sec-Fetch-Site` (`areas/deposit/ADR-0006`); a third needs
  a decision record; a page is never rendered differently by header. *Enforcement:* **review** + **static-analysis**
  (`check-datastar-attributes.sh`: Datastar attribute names against a whitelist grammar, no raw
  actions, which come from `shared-datastar`; the E2E suites' outcome assertions; DPE's
  plain-HTTP tests of the first response).
- **FAIR landing pages (ADR-0005):** every Access-Area page a persistent identifier resolves to
  embeds standards-shaped metadata in the served HTML, carries FAIR Signposting `Link` headers,
  and offers each machine-readable representation at its own URL, written from one resolved
  graph. *Enforcement:* **static-analysis** + **review**, clause by clause: one graph feeding
  every representation by `every_representation_of_a_committed_object_agrees_with_the_others`
  (`dpe-api-oai`); the headers and the one negotiation step by the five `dpe-server` handler
  tests ADR-0005 names — `a_landing_page_carries_the_metadata_and_the_link_header`,
  `the_page_links_every_representation_it_serves`,
  `every_landing_page_answer_varies_on_accept`,
  `a_harvester_asking_for_a_representation_is_redirected_to_it` and
  `an_unknown_shortcode_never_redirects_whatever_it_was_asked_for`; `shared-fair` holding no
  hardcoded path into a service module by `check-shared-paths.sh` (`just check`), which reads
  each shared crate's `src/` and `testdata/`; and FAIRness being measured at all by
  the `just fair-check` step in `REVIEW.md` (**review**).
- **Data conventions:** project files are canonical (member order = `ProjectRaw` declaration
  order, no `null`, 4-space indent); every `temporalCoverage` resolves. *Enforcement:*
  **static-analysis** (`canonical_round_trip`, `every_committed_temporal_coverage_resolves`,
  `just validate-data`).
- **Colocated docs:** each service module carries a `CLAUDE.md` (agent runbook), except the
  `shared-*` crates, which share `shared/README.md` one directory up; each bounded context, and
  any root-level component with its own vocabulary (Vitrinli, Chischtli), a `CONTEXT.md`;
  authoritative prose lives in `docs/src/`; system-wide decisions in `docs/adr/`, and any
  root-level component with its own decision history keeps its own `docs/adr/` under the
  component directory, with its own sequence from 0001 — a bare `ADR-NNNN` always names a root
  ADR, a component ADR is always cited qualified as `<component>/ADR-NNNN`, also from inside that
  component (ADR-0006). An area is such a component: `areas/<area>/docs/adr/`, cited
  `areas/<area>/ADR-NNNN`, and a capability carries no series of its own (ADR-0006; `areas/deposit/` is the first).
  *Enforcement:* **docs-only** for the runbook and vocabulary docs; **static-analysis**
  (`check-adr-refs.sh`, `just check`) for the citation rule.
- **Local-context kit budget:** ≤7 files per component. Three components exceed it, recorded:
  `areas/access/cpe`, whose kit spans the entry points of its crates and the ADRs that bound it,
  `areas/access/sync`, which needs CPE's port and contract beside its own store, and `areas/access/media`, which
  names its two consumers' vocabularies and the ADRs that bound it. A large component may instead keep seven
  files and name the rest as next reads by task, as `areas/deposit/vre-bridge` does. Splitting
  such a kit by task is open. *Enforcement:* **docs-only**.
- **Commits:** `type(scope): subject`, scope = a component above (`docs/src/git-conventions.md`
  → *Scopes*) or `dpe-data` / `ci` / `deps` / `docs`;
  one commit per scope per slice, at most 100 per PR, no merge commits. *Enforcement:*
  **static-analysis** for the format, the limit and merges (`just commit-lint`, the `gate` job);
  **review** for the commit shape.

### Banned constructs

| Locally-attractive pattern | Why it couples globally | Supported alternative | Enforcement |
|---|---|---|---|
| A `dpe-*` dependency in an `editor-*` crate (or the reverse) | Turns two deployables with a deliberate origin split into one codebase; the next agent copies the shortcut | Move the shared concept to a `shared-*` crate; pass service-specific data in as a parameter | static-analysis (`check-capability-deps.sh`, both sides) → structure (ADR-0001) |
| A capability importing a sibling capability's domain, store or web crate, or querying its tables | Turns the area's modulith into a tangle; extraction becomes impossible | Declare a port in the consumer's `ports` crate; the provider implements the adapter; wire at `<area>/server` (ADR-0003) | static-analysis for the imports (`check-capability-deps.sh`, ADR-0003), review for the tables → structure (ADR-0001) |
| Opening the area's Chischtli instance to read or write a graph another capability owns | A graph with two writers is a table with two writers; readers past the owner's ports freeze the owner's internal graph layout | Query through the owning capability's ports (`sync` for the archive projection); a new graph gets a new owner, not a second writer (ADR-0003) | review → structure (store handle visible to owners only) |
| A relative path from a `shared-*` crate into `modules/<service>/`, in a source file or a test fixture | Makes the shared crate depend on one service's layout and configuration | Take the directory or table as a parameter (`load_from(data_dir)`); the repo-root `justfile` is what may name a module path | static-analysis (`shared/*/src/*.rs` and `shared/*/testdata/**`) |
| Reading `dpe_core::Project` in the editor | The view model is lossy on `url` and `clusters`; the editor must preserve both | `ProjectRaw` → draft → `ProjectRaw` | review |
| Hardcoding a Mosaic class string (`card card-bordered`, `tooltip`) in a service's markup | Freezes the design system's CSS contract at every such call site; a tile rename breaks silently | Call the tile; add the missing tile (`tooltip`) rather than the string | review |
| A `css_class()` that assembles its string at runtime | Tailwind's `source(none)` scan never sees the class; the failure is unstyled markup with no error | Complete literal strings, one per variant | docs-only (promote) |
| A `GET` route that writes | Defeats the `Sec-Fetch-Site` CSRF control, which must exempt `GET` | `POST` for every write (ADR-0004); the two exceptions are the session idle touch (`areas/deposit/ADR-0004`) and the Google callback (`areas/deposit/ADR-0006`) | review |
| Page content or a page-to-page link that only exists once script runs | Crawlers, FAIR assessors and harvesters run no script and read the first response only | Render it in the page's Maud view; test it with a plain HTTP request (ADR-0004) | static-analysis (DPE's plain-HTTP tests) |
| A client-side framework, WASM bundle, client router or BFF for a new screen | Splits UI state between two runtimes; the page stops being citable by URL and readable by a machine without a client | A Maud view in the `web` crate plus a Datastar-enhanced fragment (ADR-0004) | review |
| Rendering a landing page differently by `Accept` | Leaves machine representations without a URL to cite or link; types every error path per media type | A dedicated URL per representation, `describedby` links, a `303` from the page as the only negotiation (ADR-0005) | static-analysis (the four `dpe-server` handler tests that bear on *this* clause — `a_browser_gets_the_page`, `a_harvester_asking_for_a_representation_is_redirected_to_it`, `every_landing_page_answer_varies_on_accept`, `an_unknown_shortcode_never_redirects_whatever_it_was_asked_for`; ADR-0005's full list is in `## Conventions`) |
| A second writer for a corpus file (`records/` from the server at startup) | "Who wrote this?" has no single answer; a tracked directory changes under git | One recipe (`just fetch-records`) as the writer; the server reads only | review |
| A dsp-cli dependency on an area crate | Turns the CLI into a second, out-of-process consumer of code meant to run inside one area's modulith on its own origin | Call the area's public HTTP surface, as any external client does | static-analysis (`cargo publish --dry-run`) → structure (ADR-0001) |

## Cross-cutting concerns

Not code components; they span the repo and are staleness-exempt here:

- **Build, toolchain and dev loop:** `MODULE.bazel`, `MODULE.bazel.lock`, `Cargo.Bazel.lock`, `.bazelrc`,
  `.bazelversion`, `.bazelignore`, `platforms/**`, `bazel/**`, `tools/**` (the Tailwind rule, `app_image`,
  version stamping), the root `BUILD.bazel`, `osv-scanner.toml`, `version.txt`; `rust-toolchain.toml` (rustup's toolchain for
  `dsp-cli`'s Cargo build and the `cargo binstall` tools), `.rustfmt.toml`, `.rustfmt-nightly`,
  `bacon.toml`, `justfile`, `flake.nix`, `flake.lock`, `.envrc`, `.node-version`, `.gitignore`, `.worktreeinclude`,
  `.commitlintrc.yml`, `.kodus-readiness.yml`, `.git-blame-ignore-revs`, `.editorconfig`,
  `.gitattributes`
- **CI:** `.github/**` — workflows, composite actions, the gate scripts
  (`check-shared-paths.sh`, `check-datastar-attributes.sh`, `check-commit-count.sh`,
  `verify-checksums.sh`, `check-adr-refs.sh`, `check-live-tests-ignored.sh`, `check-capability-deps.sh`, `check-views-no-axum.sh`,
  `check-stand-in-fixture.sh`, `check-transformation-version.sh`, `commit-advisory.sh`),
  release-please config
- **Documentation:** `docs/**` (the mdBook under `docs/src/`, ADRs under `docs/adr/`), an area's decision records under `areas/<area>/docs/adr/` (`areas/deposit/docs/**` today),
  `README.md`, `CLAUDE.md`, `CONVENTIONS.md`, `REVIEW.md`, `CHANGELOG.md`, `LICENSE`,
  `CONTEXT.md`, `ARCH-MAP.md`, `shared/README.md`
- **Agent configuration:** `.claude/**` (settings, the `add-mosaic-component` skill), `eng.yaml`
- **Observability dashboards:** `grafana-dashboards/**` — Grafana dashboards as JSON, one folder per Grafana
  folder (`vre-bridge/` today), pulled into Grafana Cloud by Git Sync from `main`; each dashboard reads the
  metrics and log lines of the service its folder names
- **Data tooling:** `scripts/**` — the Python scripts that write DPE's lookup tables and the editor's bundled vocabularies (`core/data/*.json`)
