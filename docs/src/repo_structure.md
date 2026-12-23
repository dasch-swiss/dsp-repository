# Project Structure and Code Organization

## Overview

This repository is a Rust workspace structured as a monorepo. The design system is organized as a subdirectory of the `modules/` directory, DPE sits in the Access Area at `areas/access/dpe/` and the metadata editor in the Deposit Area at `areas/deposit/editor/`; the crates shared by more than one area or capability sit in `shared/`, a sibling of `modules/` and `areas/` at the repository root.

Three files outside this book describe the repository for agents and reviewers and are kept current alongside the code: `ARCH-MAP.md` at the root (the component map — paths, public interfaces, dependency edges, boundary rules and their enforcement level), `CONTEXT.md` at the root plus one per bounded context (`areas/deposit/editor/CONTEXT.md`, `areas/deposit/identity/CONTEXT.md`, `areas/deposit/vre-bridge/CONTEXT.md`, `areas/access/CONTEXT.md`, `areas/access/cpe/CONTEXT.md`, `areas/access/sync/CONTEXT.md`, `areas/access/media/CONTEXT.md`, `areas/access/datei/CONTEXT.md`, `areas/archive/CONTEXT.md`), one per shared engine (`vitrinli/CONTEXT.md`, `chischtli/CONTEXT.md`) and one for `dsp-cli` (`dsp-cli/CONTEXT.md`), holding the domain vocabulary, and `docs/adr/` (architecture decision records). Three root ADRs describe where the layout below is headed: Bazel as the build system (ADR-0001), the three areas of the Trusted Repository grouped under `areas/` (`areas/deposit/`, `areas/archive/`, `areas/access/`), replacing `modules/` at the root, beside `shared/`, `mosaic/`, `vitrinli/`, `chischtli/` and `dsp-cli/` (ADR-0002), and one modulith per area, composed of capabilities behind consumer-defined ports (ADR-0003). Two bind how surfaces are built: every user-facing surface is a server-rendered hypermedia application (ADR-0004), and every Access-Area landing page is FAIR-assessable by machine (ADR-0005). One binds how the repository's own decision records are homed and cited: system-wide decisions live in the root `docs/adr/`, a root-level component's or an area's own decision history lives in its own `docs/adr/`, and a bare `ADR-NNNN` names the root series while `<component>/ADR-NNNN` names a component's (`dsp-cli/ADR-NNNN`, `areas/deposit/ADR-NNNN`; ADR-0006). Five concern how the Access Area grows: the shape in which CPE joins it as its second capability (ADR-0007), the rule that a capability reading the archive projection may keep its own derived read model, fed only through its ports (ADR-0008), the shape in which DaTEI joins it as its third, reading archived files through a port that `media` implements (ADR-0009), the two channels through which a build-time input reaches a capability, `sync`'s archive projection and `media`'s deposited files, one consumer each (ADR-0012), and authorisation, decided by one shared function and enforced by each surface at its own edge (ADR-0013). The Deposit Area carries the first area series, `areas/deposit/docs/adr/`: three editor decisions, the area's three capabilities, `identity`, `editor` and the VRE bridge (`areas/deposit/ADR-0004`), the VRE bridge's feeding of the Access Area's stand-ins (`areas/deposit/ADR-0005`), Google sign-in for DaSCH members beside the emailed code (`areas/deposit/ADR-0006`), and access as group membership (`areas/deposit/ADR-0007`). Where the code does not yet match an ADR (Mosaic under `modules/`, no Bazel), the ADR names the gap; this page describes the layout as it is.

```txt
modules/
└── mosaic/                    # Mosaic component library (design system)
    ├── tiles/                 # Reusable Maud UI components (crate: mosaic-tiles)
    ├── playground/            # Component playground application (crate: mosaic-playground)
    └── playground-e2e-tests/  # Playwright E2E tests for the playground

areas/
├── access/                    # Access Area
│   ├── server/                # Composition root: CLI, observability, route mounting (crate: access-server)
│   │   └── BUILD.bazel        # The binary and the production image (`:image`)
│   ├── cpe/                   # Configurable Presentation Environment (its component library, domain crate, ports, store, store builder, page assembly and host crate so far)
│   │   ├── components/        # CPE's component library (crate: cpe-components)
│   │   │   ├── src/           # The components, the chrome message catalogue, the per-project components
│   │   │   └── style/         # The seven stylesheets the components' markup is written against; a host serves them
│   │   ├── core/              # CPE's domain: config language, validation, IR, diagnostics (crate: cpe-core)
│   │   ├── ports/             # CPE's two ports, onto the archive projection and for bytes (crate: cpe-ports)
│   │   ├── projects/          # One folder per project: its SHORTCODE, its assets and the documents about its data (Incunabula so far)
│   │   ├── public/            # CPE's shared static files: the DaSCH logos and fingerprint; cpe-server embeds them
│   │   │   └── vendor/        # Vendored Datastar, with the README that records its checksum
│   │   ├── server/            # CPE's host crate: configuration, discovery, router (crate: cpe-server)
│   │   ├── store/             # CPE's read-side store: SQLite schema, loader, query layer (crate: cpe-store)
│   │   ├── store-build/       # Builds a project's store from the port's snapshot (crate: cpe-store-build)
│   │   ├── web/               # CPE's page assembly: a loaded project, its pages and fragments (crate: cpe-web)
│   │   └── web-e2e-tests/     # Playwright E2E tests on Incunabula
│   ├── datei/                 # DaTEI, the TEI edition presenter (ADR-0009)
│   │   ├── ports/             # DaTEI's two ports, `DateiFiles` and `ProjectNames`, a fake and the contract (crate: datei-ports)
│   │   ├── core/              # DaTEI's pure engine: layout, configuration, theme, painting (crate: datei-core)
│   │   ├── store/             # The read model's database type and read-only pool, and its reads (crate: datei-store)
│   │   ├── store-build/       # The Rebuild: a project's read model from its files (crate: datei-store-build)
│   │   ├── web/               # The presenter's views and the renderer, Maud only (crate: datei-web)
│   │   └── server/            # DaTEI's host crate: activation, routes, project gate, the `Datei` facade (crate: datei-server)
│   ├── sync/                  # sync, the archive projection's writer (at its minimum so far)
│   │   ├── store/             # Serves each project's Interim snapshot, by Ready token, behind CPE's archive projection port (crate: sync-store)
│   │   └── data/              # Committed fixture of project 0803 in the stand-in layout (Ready token, generation) and its PROVENANCE
│   ├── media/                 # media, the Access bucket's consumer (at its minimum so far)
│   │   ├── store/             # Serves each project's deposited files, by Ready token, behind CPE's bytes port and DaTEI's port (crate: media-store)
│   │   └── data/              # Committed fixture of the stand-in for the Access bucket: one directory per shortcode (Ready token, generation), and the PROVENANCE
│   └── dpe/                   # Discovery and Presentation Environment
│       ├── core/              # DPE's view model, caches, repositories (crate: dpe-core)
│       ├── api-oai/           # OAI-PMH 2.0 API (crate: dpe-api-oai)
│       ├── web/               # Web layer: Maud pages and components (crate: dpe-web)
│       ├── server/            # DPE's router, config and validate logic, a library (crate: dpe-server)
│       ├── store/             # DPE's answer to DaTEI's name port (crate: dpe-store)
│       ├── web-e2e-tests/     # Playwright E2E tests
│       ├── public/            # Static assets
│       └── style/             # CSS / Tailwind
├── archive/                   # Archive Area (vocabulary only so far)
└── deposit/                   # Deposit Area
    ├── docs/adr/              # The area's decision records, cited areas/deposit/ADR-NNNN (ADR-0006)
    ├── server/                # Composition root: CLI, configuration, observability, route mounting, and the production image in its BUILD.bazel (crate: deposit-server)
    ├── shell/                 # The area's document shell, sign-in link and error pages (crate: deposit-shell)
    ├── identity/              # Identity: accounts, sessions, sign-in by login code
    │   ├── core/              # Identity's domain types, rules and repository traits (crate: identity-core)
    │   ├── ports/             # What identity asks of the editor: OpenWork (crate: identity-ports)
    │   ├── store/             # Identity's SQLite store, mail transports, editor-ports and vre-bridge-ports adapters (crate: identity-store)
    │   └── web/               # Identity's pages, handlers, routes and the Identity facade (crate: identity-web)
    ├── vre-bridge/            # VRE bridge: VRE dumps into the Access Area's stand-ins (areas/deposit/ADR-0005)
    │   ├── client/            # DSP-API with the service identity, the dump's private unpacking (crate: vre-bridge-client)
    │   ├── core/              # Settings, the allowlist, refresh decisions, the shipped-input digest, DaTEI's file mapping and file manifest, outcomes (crate: vre-bridge-core)
    │   ├── inputs/            # The shipped inputs, one directory per shortcode (filegroup, in deposit-server's image)
    │   ├── lift/              # The ported dao-lift snapshot and FORMAT.md (crate: vre-bridge-lift)
    │   ├── ports/             # What the bridge asks of identity: Principal, Authenticator, Directory, the rights by group, the editor link (crate: vre-bridge-ports)
    │   ├── server/            # VreBridge: start, the refresh at start, the nightly run, the operator's refresh, one refresh, the page's routes (crate: vre-bridge-server)
    │   ├── store/             # Generations, Ready tokens, recovery, removal, the lock, the history's SQLite file (crate: vre-bridge-store)
    │   └── web/               # The bridge's pages, views only (crate: vre-bridge-web)
    └── editor/                # Metadata editor (authenticated; depositor authoring + RDU review)
        ├── core/              # Pure domain types (crate: editor-core)
        ├── ports/             # What the editor asks of identity: Actor, Authenticator, UserDirectory (crate: editor-ports)
        ├── store/             # SQLite store for the editor's tables, the identity-ports adapter (crate: editor-store)
        ├── web/               # View layer: Maud pages and the project form (crate: editor-web)
        ├── pull-requests/     # CI binary: turns approved records into pull requests (crate: editor-pull-requests)
        ├── web-e2e-tests/     # Playwright E2E tests
        ├── public/            # Static assets (incl. vendored JS)
        └── style/             # CSS / Tailwind

shared/                        # Crates shared by more than one area or capability
├── datastar/                  # Typed builder for Datastar action expressions (crate: shared-datastar)
├── fair/                      # FAIR exposure engine: resolved graphs + writers (crate: shared-fair)
├── image-viewer/              # The `<image-viewer>` IIIF deep-zoom web component and its Maud builder (crate: shared-image-viewer)
├── instant/                   # The one text an instant is written as (crate: shared-instant)
├── metadata/                  # Research-metadata wire contract (crate: shared-metadata)
├── names/                     # The shortcode and file-name rules of stand-in data (crate: shared-names)
├── rate-limit/                # Per-client-IP key extractor for the rate limiters (crate: shared-rate-limit)
├── stand-in/                  # The stand-in layout and the Ready token, reading side (crate: shared-stand-in)
└── telemetry/                 # Browser beacon contract + collector endpoint (crate: shared-telemetry)

dsp-cli/                       # Command-line client for the DaSCH Service Platform (crate: dsp-cli); a root peer, not a service

grafana-dashboards/            # Grafana dashboards as JSON, pulled into Grafana Cloud by Git Sync; no code
└── vre-bridge/                # The VRE bridge's dashboard
```

## Crate and Folder Naming Convention

**Crate names** follow the `{module}-{role}` pattern. **Folder names** strip the module prefix, keeping only the role part. `dsp-cli` is an explicit exception: it is a single crate named after the product it publishes, not after a module-plus-role pair, and its folder keeps the crate's full name.

| Crate | Folder | Role |
|-------|--------|------|
| `dsp-cli` | `dsp-cli` | Command-line client for the DaSCH Service Platform — a root peer of the areas, not a service (ADR-0002) |
| `access-server` | `areas/access/server` | The Access Area's composition root (ADR-0003) — CLI, observability, route mounting (DPE's router; CPE's nested at its base and activated over `sync-store`'s and `media-store`'s adapters; DaTEI's nested at its base and activated after CPE over `media-store`'s and `dpe-store`'s); one compression layer; no business logic |
| `dpe-core` | `areas/access/dpe/core` | DPE's view model, caches and repositories over the shared contract (zero framework deps) |
| `dpe-api-oai` | `areas/access/dpe/api-oai` | OAI-PMH 2.0 API (depends on `dpe-core`, `shared-metadata` and `shared-fair` only) |
| `dpe-web` | `areas/access/dpe/web` | Maud pages and components (`fn -> Markup`) |
| `dpe-server` | `areas/access/dpe/server` | A library — DPE's router, config and validate logic; no binary |
| `dpe-store` | `areas/access/dpe/store` | DPE's answers to another capability's port: `DpeProjectNames`, DaTEI's `ProjectNames` over `dpe-core`'s `ProjectRepository` (ADR-0003, ADR-0009); depends on `dpe-core` and `datei-ports` |
| `datei-ports` | `areas/access/datei/ports` | DaTEI's two ports (ADR-0009): `DateiFiles` and its `FileSource`, `ProjectNames`, `Shortcode`, `LogicalPath` and `PortError`; `std` and `shared-names` only. Its `testonly` `datei_ports_fake` holds the fakes and the contracts every adapter passes |
| `datei-core` | `areas/access/datei/core` | DaTEI's pure engine: the file layout, the configuration document, the chrome contract and theme validation, SVG sanitising, the bundled fonts and the table painting; no filesystem, no process, no `rusqlite` |
| `datei-store` | `areas/access/datei/store` | The read model (ADR-0008): `IrDb` (opening, schema, reads, the write that finishes a model) and `ReadModel`, the read-only pool whose reads run in `interact` |
| `datei-store-build` | `areas/access/datei/store-build` | The Rebuild: a project's read model from empty, from a `FileSource`, through `IrDb`; no filesystem, no process |
| `datei-web` | `areas/access/datei/web` | The presenter's views and the TEI renderer, reading through `datei-store`'s `ReadHandle`; Maud, no `axum` or `rusqlite` |
| `datei-server` | `areas/access/datei/server` | DaTEI's host crate: `Datei` and `DateiConfig`, the activation that builds each project's read model into `DATEI_READ_MODEL_DIR`, the routes (`shared-image-viewer`'s files among its static files), the project gate and the presenter's own SQL (until DEV-7939); only `access-server` links it |
| `cpe-ports` | `areas/access/cpe/ports` | CPE's two ports (ADR-0007, ADR-0008, ADR-0012): the `ArchiveProjection` trait with its DTOs (archive-shaped facts), an in-memory fake and the contract every adapter satisfies; the bytes port `DepositedFiles` with `FilesError`, an in-memory fake and the name rules `is_shortcode` and `is_file_name`, re-exported from `shared-names`; depends on `std` and `shared-names` alone |
| `cpe-core` | `areas/access/cpe/core` | CPE's domain (ADR-0007): the KDL config language and its validation, the IR, diagnostics, labels, language, theme and the per-request view data; depends on `kdl`, `pulldown-cmark`, `percent-encoding` and `thiserror`, on no CPE crate, and on no `maud`, `axum` or `rusqlite` |
| `cpe-components` | `areas/access/cpe/components` | CPE's component library (ADR-0007): the Maud components a page is assembled from, the chrome message catalogue and the per-project components with their registry; its seven stylesheets are plain files in `style/`, which the crate neither embeds nor serves; depends on `cpe-core`, `shared-datastar`, `shared-image-viewer`, `maud`, `pulldown-cmark` and `tracing`, and on no `mosaic-tiles`, `axum` or `rusqlite` |
| `cpe-store` | `areas/access/cpe/store` | CPE's read-side store, a derived read model (ADR-0008): the SQLite schema (`schema.sql`), the type that opens and owns a project's in-memory database, and the query layer that answers the validator's questions about a project's data and assembles a page's data; depends on `cpe-core`, `rusqlite`, `thiserror` and `tracing`, and on no `maud` or `axum`; `cpe-web` depends on it |
| `cpe-store-build` | `areas/access/cpe/store-build` | The builder of CPE's store, a library (ADR-0007): `CuratedValues::parse` reads a project's curation file against its snapshot, `build` turns the snapshot the archive projection port serves, those curated values and a project's `remodel {}` block into the store's rows, with the project's hook where the block declares one (`hooks::HOOKS`), and `sql` renders them as the SQL text `cpe-store` opens; depends on `cpe-core`, `cpe-ports`, `serde_json`, `thiserror` and `unicode-normalization`, and on `sync-store` and `rusqlite` for its tests only; `cpe-server` is its consumer |
| `cpe-web` | `areas/access/cpe/web` | CPE's page assembly (ADR-0007): `project::Project`, a project loaded from its KDL, its store's SQL text and its narrative, and validated; `page`, which renders a page, the compound viewer's fragment, the overview of the projects and the not-found pages from `cpe-components`' parts; `share_link`, the canonical URL of a view; it holds no routes; depends on `cpe-core`, `cpe-store`, `cpe-components`, `shared-image-viewer`, `maud` and `thiserror`, and on no `axum` or `rusqlite`; `cpe-server` is its consumer |
| `cpe-server` | `areas/access/cpe/server` | CPE's host crate, a facade in the shape of `dpe-server` (ADR-0007): `CpeConfig` (`cpe.toml`, `CPE_*`), `Cpe` with `router()`, `base()`, `activate()` and `projects()`, `MatchedRoute`, discovery of the project folders on disk by their `SHORTCODE`, each project's configuration, narrative and curation read at activation through `cpe-ports`' `DepositedFiles` and its store built from the snapshot `ArchiveProjection` serves (through `cpe-store-build`; `sync-store` and `media-store` for its tests only), the shared static files compiled in, each project's assets served from an inventory, the overview of the projects at the router's root, and one route per configured page closed by CPE's own fallback. No `pub` signature names a type of another CPE crate. It answers 503 until it is activated and for a project that failed to activate, and 404 for one with no Ready token. `access-server` mounts it at `Cpe::base()` |
| `sync-store` | `areas/access/sync/store` | `sync` at its minimum (ADR-0007): `LiveArchiveProjection`, CPE's `ArchiveProjection` served from the stand-in subtree `SYNC_DATA_DIR` names (default the committed fixture `areas/access/sync/data/`): a project is known by its Ready token, and its Interim snapshot is read from the generation the token names, in an interim format version it reads; depends on `cpe-ports`, `shared-names`, `shared-stand-in` and no other CPE or DPE crate |
| `media-store` | `areas/access/media/store` | `media` at its minimum (ADR-0012): `LiveDateiFiles`, DaTEI's `DateiFiles` over the same directory, by file manifest; `LiveDepositedFiles`, CPE's `DepositedFiles` served from the stand-in directory `MEDIA_DATA_DIR` names (default the committed fixture `areas/access/media/data/`), a project known by its Ready token and its files read from the generation the token names, every file it holds, with no file refused for want of a right; depends on `cpe-ports`, `shared-names`, `shared-stand-in` and `tracing`, and on no other CPE or DPE crate |
| `shared-datastar` | `shared/datastar` | A typed builder for Datastar action expressions (`@get(…)`, `@post(…)`), spliced into Maud attribute values (attribute names stay Maud literals); depends on nothing but `std` — used by DPE, CPE and the editor |
| `shared-fair` | `shared/fair` | The FAIR exposure engine: one resolved graph per published object and one writer per representation over it (ADR-0005) — `dpe-api-oai` is its only consumer today |
| `shared-image-viewer` | `shared/image-viewer` | The IIIF deep-zoom viewer CPE and DaTEI share (ADR-0007): the `<image-viewer>` web component with a vendored OpenSeadragon compiled in, the `Viewer` Maud builder, `head_tag` and `asset`, which a host serves under its own prefix; derived from dsp-incubator's `shared/dasch-image-viewer`; depends on `maud`, `serde` and `serde_json` and on no crate of either capability — used by `cpe-components`, `cpe-web`, `cpe-server`, `datei-server`, `datei-store` and `datei-web` |
| `shared-instant` | `shared/instant` | The one text an instant is written as, in JSON, SQLite columns and files: UTC with three fractional digits — used by `editor-core`, `editor-store`, `editor-web`, `identity-store`, `vre-bridge-client`, `vre-bridge-store` and `vre-bridge-server` |
| `shared-metadata` | `shared/metadata` | The research-metadata wire contract and the rules for reading a value out of it — shared by DPE and the editor |
| `shared-names` | `shared/names` | The name rules of a project's stand-in data, `is_shortcode` and `is_file_name`, applied to a caller's string before it reaches storage; depends on nothing but `std` — used by `cpe-ports` (re-exported), `media-store`, `sync-store`, `shared-stand-in`, `vre-bridge-core`, `vre-bridge-store` and `vre-bridge-server` |
| `shared-rate-limit` | `shared/rate-limit` | The key extractor the per-IP rate limiters use, `RightmostXffKeyExtractor`: the rightmost `X-Forwarded-For` entry, falling back to the connection peer address — shared by DPE, the access server and the Deposit Area's services |
| `shared-stand-in` | `shared/stand-in` | The reading side of the stand-in contract: the layout `<root>/<shortcode>/<generation>/`, the names of the files the bridge writes into a generation, the interim format versions a reader accepts, `Generation`, the Ready token (`ReadyToken`, `Provenance`, its canonical JSON encoding and its parser), `read_token`, `generation_dir`, `known_projects` and the check that refuses symlinks, `entry_kind`; never writes; depends on `shared-names`, `serde`, `serde_json` and `thiserror` — used by `sync-store` and `media-store`, and by the VRE bridge's `vre-bridge-store`, `vre-bridge-core` and `vre-bridge-server` |
| `shared-telemetry` | `shared/telemetry` | Browser beacon contract, validation, and the collector endpoint — shared by DPE and the editor |
| `deposit-shell` | `areas/deposit/shell` | The Deposit Area's document shell: page (the editor's header and footer) and bridge page (the VRE bridge's header and minimal footer), the 403, 404 and problem pages, the sign-in link (`safe_next`, `login_url`), the RDU-only text, and each app's base (`apps`: `/editor`, `/vre-bridge`); `maud`, `mosaic-tiles` and `tracing` only |
| `identity-core` | `areas/deposit/identity/core` | Identity's domain: accounts, sessions, login codes, the login and session rules, the repository traits (zero framework deps) |
| `identity-ports` | `areas/deposit/identity/ports` | What identity asks of the editor: `OpenWork`; `std` only |
| `identity-store` | `areas/deposit/identity/store` | Identity's SQLite store (`identity.sqlite`), the mail transports, `LiveAuthenticator` and `LiveUserDirectory` behind `editor-ports`, and `LiveBridgeAuthenticator` and `LiveBridgeDirectory` behind `vre-bridge-ports` |
| `identity-web` | `areas/deposit/identity/web` | Identity's login and depositor pages, their handlers and routes, and the `Identity` facade `deposit-server` starts and mounts |
| `vre-bridge-lift` | `areas/deposit/vre-bridge/lift` | A project dump as the interim snapshot `FORMAT.md` beside it specifies, in memory: the selection, the public guard, what is left out and access rights, and dsp-incubator's `dao-lift` `snapshot` as a library; `oxigraph`, `oxsdatatypes`, `quick-xml` and `thiserror` only, used by the VRE bridge's own crates alone |
| `vre-bridge-core` | `areas/deposit/vre-bridge/core` | The VRE bridge's pure logic: its settings parsed from the `EDITOR_VRE_BRIDGE_*` strings, the allowlist and server ids, whether a refresh is forced or checks changes from T − 60 s, the shipped-input digest, DaTEI's file mapping and the file manifest, and a refresh's outcome and exit status; no network, and no file read but the shipped inputs |
| `vre-bridge-store` | `areas/deposit/vre-bridge/store` | The writing side of the stand-in contract, the only code that writes the `sync` and `media` subtrees: a new generation per refresh, the Ready tokens replaced by one rename each, `media` before `sync`, the rollback, recovery and removal, the comparison of a refresh's output with what is online, and the lock with the nightly-run, start and empty records, and a path's free space; and the bridge's history, its own SQLite file `vre-bridge.sqlite` written by one writer thread; synchronous file-system and SQLite calls, linked by `vre-bridge-server` alone |
| `vre-bridge-client` | `areas/deposit/vre-bridge/client` | The VRE bridge's DSP-API client: Ed25519 service-identity tokens, the project lookup, the change check, the export lifecycle, the dump's download and its unpacking into a private `0700` directory, anonymous file downloads; used by `vre-bridge-server` alone |
| `vre-bridge-ports` | `areas/deposit/vre-bridge/ports` | What the VRE bridge asks of identity: `Principal`, `Authenticator`, `Directory`, and the rights mapped from groups (`may_see_bridge`, `may_refresh`, `may_override`, each held by `staff`), and whether the bridge's header links the editor (`has_editor_access`); `std` only |
| `vre-bridge-web` | `areas/deposit/vre-bridge/web` | The VRE bridge's pages as `fn -> Markup` over `deposit-shell`'s `bridge_page` (the status page, the History page, the Overrides page and its confirmation, the drift banner, the 403 and the 404) and its navigation; no handler, no axum; linked by `vre-bridge-server` alone |
| `vre-bridge-server` | `areas/deposit/vre-bridge/server` | The VRE bridge's entry crate: `VreBridge`, which `deposit-server` builds and starts, with start-time recovery, the refresh at start, the nightly run's schedule, the nightly run and the operator's refresh; one refresh of a project, from recovery and the change check through the export, the dump's download, unpacking and lift, and a DaTEI project's mapped files, to a new generation in both subtrees, and the outcome's report; behind the `Vre`, `Report` and `Clock` traits, so tests replace the network, the report and the time; and the page's routes (`GET /vre-bridge`, `GET /vre-bridge/history`, `POST /vre-bridge/projects/{shortcode}/refresh`, and with `EDITOR_VRE_BRIDGE_OVERRIDES` on `GET`/`POST /vre-bridge/overrides` and `GET /vre-bridge/overrides/confirm`) with their `Staff` extractor, behind `VreBridge::router` |
| `editor-core` | `areas/deposit/editor/core` | Pure domain types for the editor (zero framework deps) |
| `editor-ports` | `areas/deposit/editor/ports` | What the editor asks of identity: `Actor`, `Authenticator`, `UserDirectory`; `std` only |
| `editor-store` | `areas/deposit/editor/store` | The editor's SQLite store (`editor.sqlite`) and `LiveOpenWork` behind `identity-ports` |
| `editor-web` | `areas/deposit/editor/web` | The editor's HTTP surface: pages, the project form, handlers and routes, behind the `Editor` facade |
| `deposit-server` | `areas/deposit/server` | The Deposit Area's composition root and binary: both stores, identity's, the editor's and the VRE bridge's routers merged |
| `editor-pull-requests` | `areas/deposit/editor/pull-requests` | CI binary: opens pull requests for approved records |
| `mosaic-tiles` | `mosaic/tiles` | Reusable UI component library |
| `mosaic-playground` | `mosaic/playground` | Component showcase application |

## Shared Crates

**A crate that more than one area, or more than one capability of an area, depends on lives under `shared/`, never inside a service module or a capability** (ADR-0002). As soon as a second area or capability takes a dependency on it, move it and rename it to `shared-{role}` in the same commit.

The directory is the ownership signal, and four things read it:

- **CI path filters.** The path-filtered workflows key on a module glob — `areas/access/dpe/**`, `areas/access/server/**`, `areas/access/cpe/**`, `areas/access/sync/**` and `areas/access/media/**` for DPE's preview, Scout and a11y jobs, `areas/deposit/**` for the editor's. A shared crate left under one service's module is invisible to every other service's jobs: no preview deployed, no image scanned. (`check`, `test` and `gate` carry no path filters, so compilation and tests are never the gap — which is what makes this easy to miss.)
- **Dev-loop watch lists.** `bacon.toml`'s `serve` and `serve-editor` jobs each watch their own module directory (the editor's also watches `areas/deposit/identity` and `areas/deposit/shell`). A shared crate outside `shared/` stops triggering a rebuild for whichever service does not own it, with no error — you keep testing a stale binary.
- **Directory-scoped agent instructions.** `areas/access/dpe/CLAUDE.md` governs everything under `areas/access/dpe/`, so a shared crate parked there takes its rules from one service's file. Repo-wide files are not directory-scoped, but they do accumulate crate-specific lines — `REVIEW.md` names module paths such as `dpe-server`'s `page_url.rs` — and those need to name the real location.
- **The dependency direction.** `shared-*` crates depend on no service crate. Anything that needs to know about one service's routes, data or configuration does not belong in one — pass it in as a parameter instead. Both halves fail the build: a service dependency fails Bazel's `visibility` check, as no service target grants a shared crate, and a hardcoded path into another module is caught by `just check-shared-paths` (`.github/scripts/check-shared-paths.sh`).

`mosaic-*` predates the convention and stays as it is: it is already a peer of the services rather than a child of one, which is the property that matters.

**The rule covers the shareable part of a crate, not necessarily the whole crate.** `dpe-core` was not moved wholesale when the editor came to need the data contract: it mixes the contract with DPE's caches, repositories, cluster logic and a DSP-API HTTP client, and moving all of it would have made every one of those a shared concern. What moved is the contract — `shared-metadata` — and `dpe-core` now depends on it like any other consumer. Read the rule as *the shared thing lives under `shared/`*; where the shared thing is a subset of a crate, extract the subset.

**The rule covers crates, not content.** `areas/access/dpe/server/data` stays under DPE even though the editor consumes it: DPE owns it, and the editor reads an image-baked snapshot through an explicit `EDITOR_DATA_DIR` seam rather than a compiled-in path — see [Editor Operations](./editor/operations.md#data-directory-a-deliberate-build-input). Two of the four signals do have analogues there, accepted knowingly: a data-only change matches `areas/access/dpe/**`, so it deploys a DPE preview but no editor preview, and `serve-editor`'s watch list does not restart the editor on a data edit. Both become visible only once the editor reads records, and both are cheaper to fix in place than a wholesale move would be.

## API Crate Pattern

Each API is a separate crate under `areas/access/dpe/`:

- **Naming**: `dpe-api-{name}` (e.g., `dpe-api-oai`)
- **Dependencies**: `shared-metadata` for the contract, `dpe-core` for the view model, and any `shared-*` crate it needs — `dpe-api-oai` takes `shared-fair` for the DataCite and Dublin Core mappings; never depends on other API crates or `dpe-web`
- **Entry point**: Exports a handler function (e.g., `pub async fn oai_handler(...)`)
- **Composition**: `dpe-server` wires the handler into the Axum router

For detailed crate responsibilities and the dependency graph, see [DPE Project Structure](./dpe/project_structure.md).
