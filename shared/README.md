# Shared

Crates that exist only to be depended on by more than one area, or by more than one capability of an area (ADR-0002). A crate lands here as soon as a second area or capability depends on it, and is named `shared-{role}`; see `docs/src/repo_structure.md` → *Shared Crates* for the rule and why the directory, not just the crate name, is what matters. Until the areas of ADR-0002 land, the areas are today's two services, DPE and the metadata editor.

```txt
shared/
├── datastar/          # Typed builder for Datastar actions (crate: shared-datastar)
├── fair/              # FAIR exposure engine: resolved graphs + representation writers (crate: shared-fair)
├── image-viewer/      # The `<image-viewer>` IIIF deep-zoom web component and its Maud builder (crate: shared-image-viewer)
├── metadata/          # Research-metadata wire contract (crate: shared-metadata)
├── names/             # The shortcode and file-name rules of stand-in data (crate: shared-names)
├── rate-limit/        # Per-client-IP key extractor for the rate limiters (crate: shared-rate-limit)
├── stand-in/          # The stand-in layout and the Ready token, reading side (crate: shared-stand-in)
└── telemetry/         # Browser beacon contract + collector endpoint (crate: shared-telemetry)
```

Shared crates depend on no service crate. Anything that needs to know about one service's routes, data or configuration takes it as a parameter instead of reaching for it.

Both halves of that rule are enforced, not just reviewed. A `dpe-*` or `editor-*` dependency in a shared crate's `BUILD.bazel` is a dependency cycle and fails to build. A hardcoded *path* into a service module compiles fine, so `just check` greps for one: see `.github/scripts/check-shared-paths.sh`, which fails on a `../`- or `modules/`-rooted path into any module under `modules/` appearing in a shared crate's `src/`. Prose cross-references are untouched: the crate names (`dpe-core`, `dpe_core::…`) carry no slash.

## `shared-metadata` (metadata/)

The research-metadata wire contract, shared by `dpe-*` and `editor-*`. Contains:

- **Contract types**: `ProjectRaw` and everything it is built from (`AccessRights`, `LegalInfo`, `License`, `Attribution`, `Publication`, `Grant`, `TemporalCoverage`, `Discipline`, `Funding`, …), plus `Person`, `Organization`, `Record` and `AuthorityFileReference`
- **Reading rules**: `is_placeholder` (`"MISSING"` / `"CALCULATED"`), `multilingual_value` (the deterministic lookup key), `is_valid_shortcode`, `is_role_job_title`, `parse_url_value` (the `url` member's two authority-file references)
- **Contributor resolution**: the `ContributorLookup` trait and `is_organization_id`, which tells the two kinds of id apart. The trait is here rather than in a consumer because resolving an `Attribution` id to a `Person` or an `Organization` is a rule over the contract's own types; each consumer supplies the corpus behind it (`dpe-core`'s `CachedContributorLookup` over the committed files, the editor's over the published corpus plus its pending proposals)
- **`Multilingual`**: the language-tag-to-text map every multilingual field uses. A `BTreeMap` with an open `String` tag, so serialization is alphabetical and deterministic (`ar` is live in two committed files, so a closed de/en/fr/it enum would drop content)
- **Temporal resolution**: `w3cdtf` formatting, the ChronOntology period table and the offline enrichment table, and `temporal_coverage::{resolve_in, completeness_gap}` — the single rule `access-server validate`, the OAI-PMH mapping and the editor all apply
- **Per-project checks**: `checks::{check_project, contributor_refs}` — the rules `access-server validate` applies to one project, reported as findings keyed by member and ordinal (`("temporalCoverage", Some(2))`) rather than by file, so the editor can render them per field. Whether a contributor id resolves stays with the caller: DPE's corpus is `persons/` plus `organizations/`, the editor's is the published corpus plus its own pending entity proposals

It was extracted from `dpe-core` rather than moved with it: `dpe-core` mixes the contract with DPE's caches, repositories, cluster logic and a DSP-API HTTP client, none of which is shared. What stayed behind is DPE's `Project` view model and both `From` impls (lossy on `url`'s original form and on `clusters`, which the editor must preserve), plus the caches on `dpe_core::Corpus` — those load from the data directory `DpeConfig` names, one service's configuration.

Table loading is therefore exposed as `load_from(data_dir)` and never reaches for a directory itself; `dpe-core`'s `Corpus` caches the result and passes its own `data_dir()`. The same reason keeps the crate free of any relative path into `areas/access/dpe/server/data`: the test that validates the committed enrichment table lives in `dpe-core`, beside the data it reads.

Dependencies: `serde`, `serde_json`, `tracing`.

The workspace enables `serde_json`'s `preserve_order` feature, which the editor's canonical project writer requires: it round-trips `ProjectRaw` through `serde_json::Value` to strip `null` members, and `Value` alphabetises every key unless the feature is on. With it, output follows the struct's declaration order, which is what the 85 committed project files hold. Two consequences to know: `Map::remove` becomes swap-remove (use `retain` to drop members in place), and a `HashMap` field would serialize in its own random iteration order, which is why multilingual fields are `Multilingual` rather than `HashMap`.

`testdata/` holds two supported cross-crate test fixtures, not private ones: `0803-records.json` (a plain record) and `0862-records.json` (the one committed record carrying the full technical file metadata). `record.rs`'s own tests `include_str!` both; `dpe-api-oai`'s `get_record` and `test_utils` tests read `0803-records.json` by relative path. That direction (a service crate reading into a shared crate) is the allowed one, and these are the single copy of each sample, so moving or renaming one breaks those call sites at compile time; update them in the same commit. They live here rather than under `areas/access/dpe/server/data/` because `record.rs` is what reads them, and a shared crate takes no path into a service module.

## `shared-datastar` (datastar/)

The typed builder for Datastar expressions, the value of a `data-on:*` attribute. `shared_datastar::get(path)` and `shared_datastar::post(path)` return a `Get` or a `Post`; both implement `Display` and are spliced into a Maud attribute value, e.g. `a href=(href) data-on:click=(datastar::plain_click(datastar::get(tab_url))) { … }` with `use shared_datastar as datastar;` at the call site. Contains:

- **`Get`**: `plus_js(expr)` appends a JS expression to the path (`'path' + <expr>`); `retry_never()` adds `{retry: 'never', retryMaxCount: 0}`, for a request a retry would only make stale (DaTEI's as-you-type filters and search popover), and the two keys are emitted together, so a request is not retried whichever of them a bundle honours for network failures (DEV-7366); `form()` adds `{contentType: 'form'}`, which for a GET puts the closest form's fields in the query string, and `form_with_id(id)` does so for a control that stands outside its form (DPE's search box); `when(guard)` runs the action only while a JS expression holds, and `after(expr)` evaluates an expression first
- **`Post`**: `submitter_first()` prefers the submitting button's `formAction` (`evt.submitter?.formAction || 'path'`), and `form()` adds `{contentType: 'form'}`
- **`plain_click(action)`**: the `data-on:click` value of a link that changes the page in place. It prevents the default and runs the action for an unmodified primary click only, so Cmd-, Ctrl-, Shift- and Alt-click keep what the browser does with a link. The attribute carries no `__prevent`, which would cancel every click
- **`submit_naming_focus()`**: submits the control's form natively, naming the control as the form's `focus` field for the page it leads to
- **`page_keys(prev, next)`** and **`keep_arrow_keys()`**: the one implementation of "Left and Right turn the page". `page_keys` is the `data-on:keydown` value of the region being read, which must be able to hold focus; each side is a `PageTurn`, the URL to navigate to (`Navigate`) or the fragment request the link's click makes (`Fetch`), rendered into the expression by the server. It turns once per press and not with a modifier, leaves the key to the browser while something around the focus still scrolls sideways that way, and is `None` with no page on either side. `only_when_focused()` narrows it to keys pressed on the region itself, not on something in it, for a region that is a Tab stop (DaTEI's text; CPE's reader is none, so its keys act from the links in it). A part of the region that uses the arrows itself (an image viewer, a form control) sits in an element whose `data-on:keydown` is `keep_arrow_keys()`, so the region needs no list of exceptions. Used by CPE's reader and DaTEI's reading page
- **Path encoding**: `'`, `` ` `` and `\` in the path are percent-encoded, so a path cannot end the JS string it is written into

Maud HTML-escapes the value when it is spliced in (`&` becomes `&amp;`, which the browser decodes before Datastar reads it), so the crate does not escape for HTML. Attribute names stay Maud literals, because Maud takes only literal tokens as attribute names; `.github/scripts/check-datastar-attributes.sh` holds them to a whitelist grammar and rejects a raw action. Signal names and JS expressions are not typed.

Used by `dpe-web`, `editor-web`, `cpe-components` and `datei-web`.

Dependencies: none (`maud` in the test target only).

## `shared-image-viewer` (image-viewer/)

The `<image-viewer>` web component, an IIIF deep-zoom viewer on a vendored OpenSeadragon running in a shadow root, with a thin Maud helper. Contains:

- **`Viewer`**: the builder that renders the element, a `maud::Render`; it carries attributes only, and every behaviour is in the bundled `image-viewer.js`
- **`asset`** and **`ASSET_PREFIX`**: the element's files (its module, OpenSeadragon, the control sprites, the licence and `VENDOR.lock`), compiled in through an enumerated `include_bytes!` table, looked up by path; a path with an empty, `.` or `..` segment is refused, so a host forwards a request tail straight in
- **`head_tag`**: the `<script type="module">` tag that registers the element, given the prefix the host serves the files under
- **`Auth`**: whether the browser sends credentials with its IIIF requests
- **`ViewerOptions`**, **`HomeFit`** and **`ViewerOptionsError`**: the element's allow-listed behaviour options, read from a host's configuration (serde), layered with `merged` and checked with `validate`

Each host serves the files itself under its own prefix, with `nosniff`: `cpe-server` under `_static/image-viewer/` at its base and under each project, `datei-server` under `{base}/_static/image-viewer/`. The crate serves no route and knows neither host's URLs.

Two consumers: CPE (`cpe-components`, `cpe-web`, `cpe-server`) and DaTEI (`datei-server`; `datei-store`, which reads a configured viewer's options as `ViewerOptions`; `datei-web`, which renders it). It keeps the third-party bans of the `image-viewer` role, no web framework and no database crate, which `check-capability-deps.sh` applies to `shared/image-viewer` by name (ADR-0007). Its README is the element's contract: attributes, events, the JS control surface, the overlay layer and the OpenSeadragon update procedure.

Dependencies: `maud`, `serde`, `serde_json`.

## `shared-fair` (fair/)

The FAIR exposure engine of ADR-0005: one resolved graph per published object, and one writer per representation reading it. Contains:

- **Resolved graphs**: `ProjectGraph` and `RecordGraph`, built once from the contract types. `ProjectGraph::build(raw, ctx, records)` applies agent resolution, placeholder filtering, multilingual preference and temporal-coverage resolution; `RecordGraph::build(record)` infers a record's creators from the record alone, which is why it takes no context. The mandatory-creator fallback is resolved once too, but as a derived accessor — `creators_with_fallback()` on each graph — rather than in `build`: only the representations DataCite's mandatory-creator rule governs apply it, and Dublin Core deliberately does not, because `oai_dc` names no creator an object does not have. Every representation of one object then reads the same facts and none of them can disagree. Their supporting refs — `ProjectAgent`, `RecordCreator`, `AgentKind`, `LicenseRef`, `TemporalRef`, `DisciplineRef`, `SpatialRef`, `FundingRef`, `PublicationRef`, `PartRef` — carry facts, not any one standard's vocabulary
- **`ResolveContext`**: what resolution needs, passed in rather than reached for — a `shared_metadata::ContributorLookup` and the two temporal tables. A consumer adapts its own store behind them; the crate reads no directory and holds no cache
- **Writers**: `project_to_datacite`, `project_to_dublin_core`, `record_to_datacite`, `record_to_dublin_core`, over `DataCiteRecord` and `DublinCoreRecord` in `types.rs`. Each maps graph facts into its own standard's terms; the vocabulary tables that need no lookup (`map_contributor_type`, `license_identifier_to_label`, `infer_subject_scheme`, `extract_year`, …) sit in `helpers.rs`

It was extracted from `dpe-api-oai` rather than left there. DataCite and Dublin Core are what OAI-PMH serves, so the mappings were not misplaced; the writers that join them are. Left in place, an OAI crate would come to own schema.org JSON-LD, a Signposting link set and Turtle, none of which OAI-PMH has anything to do with, and `dpe-server` would depend on an API crate for non-API code. What stayed behind in `dpe-api-oai` is OAI-PMH protocol, not exposure: the envelope and XML builder, the six verbs, the `oai:dasch.swiss:` identifiers, the set specs, the date filters, `OaiRecord` and `OaiRecordHeader`. Also staying behind are the corpus-wide tests over the committed data (`api-oai/src/metadata/corpus.rs`) — they live beside the data they read, because a shared crate holds no path into a service module.

Only `ProjectGraph::build`, `RecordGraph::build` and `PartRef::from_record` take a wire-contract root aggregate (`&ProjectRaw`, `&Record`); a builder's own private helpers may take one to decompose construction, and no public writer takes anything but a graph or a graph-derived field. That is what keeps resolution to one place: a writer cannot reach past the graph and re-derive a fact its own way.

No web framework, no Maud, no routes: a writer returns a `String` or a `serde_json::Value`, and the consuming service turns that into a response. Nothing here knows where a page is rendered or what its URLs look like.

Two consumers today: `dpe-api-oai` for the OAI writers, and `dpe-server` for the landing page's JSON-LD, meta tags and Signposting links. Unlike the other two crates here, `shared-fair` was shared from the start rather than on a second consumer's arrival, because ADR-0005 names the ones after those: DPE's record pages and CPE in the Access Area, and the Deposit Area, where a depositor assesses a project's FAIRness before submitting it.

Dependencies: `shared-metadata`, and `serde_json` at runtime — the JSON-LD writer's output type is `serde_json::Value`, taken from the workspace so `preserve_order` holds. Nothing else.

## `shared-names` (names/)

The name rules every reader and writer of a project's stand-in data applies to a caller's string before it reaches storage:

- **`is_shortcode`**: four hexadecimal digits, upper case. Stricter than `shared-metadata`'s `is_valid_shortcode`, so the five-character shortcodes `0801a`–`0801e` are refused: a metadata-only split of BEOL, with no bucket prefix of its own
- **`is_file_name`**: one or more `/`-separated segments, each non-empty, of `[A-Za-z0-9._-]` and not starting with `.`, so no name climbs out of a project's subtree by its spelling. A file-system reader must still refuse symlinks, which the rule cannot see

`cpe-ports` re-exports both, so CPE's callers name them as `cpe_ports::is_shortcode`; `media-store`, `sync-store`, `shared-stand-in`, `vre-bridge-store` and `vre-bridge-core` use them directly. `vre-bridge-server` is granted the crate for when it comes to use it (ADR-0002). It is a permanent crate, part of the small closure CPE's crates may be copied with (ADR-0007).

Dependencies: none.

## `shared-rate-limit` (rate-limit/)

The client-IP key the rate limiters bucket on. Contains `RightmostXffKeyExtractor`, a `tower_governor` `KeyExtractor` that keys on the rightmost `X-Forwarded-For` entry and falls back to the connection peer address when the header is absent or unparsable.

The rightmost entry is the one Traefik appends, so it is proxy-authored; the leftmost is whatever the client sent. `tower_governor`'s own `SmartIpKeyExtractor` takes the leftmost, so a client rotating that header would get a fresh bucket per request and the limiter would stop limiting. The crate exists so that choice is made once, with its tests, rather than per service.

It is shared because the Access and Deposit Areas both rate-limit by client IP: `dpe-server` (the OAI-PMH endpoint), `access-server` (its `/telemetry/collect`), `editor-web` and `identity-web` (their rate-limited routes) and `deposit-server` (its `/telemetry/collect`). Each service keeps its own limiter configuration: the `per_ip_limit!` macros and the quotas stay where they are, and only the extractor is shared.

Dependencies: `axum` and `tower_governor`.

## `shared-stand-in` (stand-in/)

The reading side of the stand-in contract: where a project's data lies in a stand-in subtree (`sync`'s or `media`'s), and the Ready token that says which generation is current. Each subtree root holds `<root>/<shortcode>/`, with the token `.ready` and one directory per generation in it; a reader reads the token, then only below `<root>/<shortcode>/<generation>/`. What the bridge and its readers must agree on is defined here once. Contains:

- **`SNAPSHOT_FILE`**, **`RIGHTS_RECORD_FILE`**, **`FILE_MANIFEST`**: the names of the files the bridge writes into a generation: `snapshot.nq` in `sync`, `access-rights.json` and, for a DaTEI project, `file-manifest.json` in `media`
- **`READABLE_INTERIM_FORMAT_VERSIONS`**: the interim format versions `sync-store` reads. The version the bridge writes is `vre-bridge-lift`'s `INTERIM_FORMAT_VERSION`
- **`entry_kind`**: what a path is: a directory, a regular file, or anything else, a symlink among them, which is never followed. Each reader refuses a symlink through it, with an error of its own
- **`Generation`**: a generation's directory name, `YYYYMMDDTHHMMSSZ-xxxxxxxx` (a UTC time, then 8 lowercase hex digits). `Generation::parse` checks the shape only; generations are never compared for order, and making a new name is the writer's
- **`ReadyToken`** and **`Provenance`**: the token's fields, with `ReadyToken::to_bytes`, the canonical encoding (compact JSON, fields in a fixed order, one trailing newline), and `ReadyToken::parse`, which refuses another `token_version`, a generation of the wrong shape, a server id not `[a-z0-9-]{1,32}` (`is_server_id`, the rule the bridge's allowlist takes its server ids by) and an inputs digest not `sha256:` plus 64 lowercase hex digits, and ignores fields it does not know; `previous_generation` is required, `null` for a first generation. Provenance is every field but `token_version` and `previous_generation`
- **`read_token`**, **`generation_dir`**, **`known_projects`**: resolving a project through its token, and listing the shortcodes whose directory holds one. A shortcode that fails `is_shortcode` is unknown without touching the file system; a symlinked project directory or token is refused (`TokenError::Unreadable`), as is a malformed or oversized token (`TokenError::Invalid`). `generation_dir` is a path only: a reader refuses a symlink at and below it itself, through `entry_kind`
- **`ReadyTokenPoll`**: the poll a reader of a subtree runs to announce change. `start` reads every token as a baseline, then a thread of its own, named by the caller, reads them again each interval and calls each callback (an `Arc<dyn Fn(&str) + Send + Sync>`; `add` takes a further one) with the shortcode of every project whose token appeared, changed or went. A callback runs on that thread, so it hands off and returns; one that panics is logged and the others are still called. Dropping the poll stops the thread. Each reader runs its own over its own subtree and forwards to the listeners of its own port, so the crate depends on no port
- **`LazyPoll`** and **`DEFAULT_POLL_INTERVAL`**: what a reader's `subscribe` holds: a `ReadyTokenPoll` over its root, on a thread it names, that the first `subscribe` starts and each later one is added to, polling every 30 s unless `with_interval` says otherwise. A reader only maps its port's listener to the callback

It assumes nothing of the file system beyond an atomic rename within one directory, so it works on NFS: no file-system notifications, no directory exchange. Writing a generation or a token, and replacing or removing one, is the VRE bridge's alone and lives only in `vre-bridge-*` (ADR-0002), so no reader holds the code to write the subtrees. The readers, `sync-store` and `media-store`, use it; so do the VRE bridge's `vre-bridge-store`, the writing side, `vre-bridge-core` for the token's type, the server-id rule and the reserved names, and `vre-bridge-server` for the token it builds and the names it writes. It ends with the stand-ins.

Dependencies: `shared-names`, `serde`, `serde_json`, `thiserror`, `tracing`.

## `shared-telemetry` (telemetry/)

The browser telemetry contract and the endpoint that consumes it. A library crate so fuzz targets can test the real code, and so the beacon has one implementation across `dpe-server` and `deposit-server` rather than a fork per service. Contains:

- **Beacon types**: `BeaconPayload`, `Signal`, `WebVitalSignal`, `ErrorSignal`, etc. (serde deserialization for browser beacons)
- **Origin validation**: `is_allowed_origin()` — validates dasch.swiss subdomains
- **Traceparent validation**: `is_valid_traceparent()` — W3C traceparent format validation
- **Collector endpoint**: `collector::collect_route(namespace, normalize_page_url)` — converts beacons to OTel metrics and structured logs. `namespace` sets the instrumentation scope (`dpe.browser`, `editor.browser`) and is a required argument so it cannot be omitted and silently rename the scope a dashboard filters on. `normalize_page_url` bounds the `page.url` metric attribute to a known set of routes

The contract modules depend on `serde` only; `collector` additionally pulls in `axum`, `opentelemetry`, `tracing` and `url`.

Page-URL normalization is **not** in this crate: a shared crate depends on no service crate, and a route table is exactly one service's data. `dpe-server` and `deposit-server` each own a `page_url.rs` and pass its `normalize_page_url` fn into `collect_route`; `deposit-server`'s asks `identity-web`'s first.
