# AI Agent Guide for `access-server`

The Access Area's composition root (ADR-0003), binary `access-server`; DPE-specific guidance is
in `areas/access/dpe/CLAUDE.md`.

## What this crate is

`main`, CLI dispatch (`serve`, `validate`, `healthcheck`), OTel/Pyroscope init and router
assembly — nothing else. Per ADR-0003, a composition root "holds no adapter logic": it constructs
each capability and injects it, and mounts routes, but does not implement business logic of its
own. It wires three capabilities, DPE, CPE (ADR-0007) and DaTEI (ADR-0009), without one depending on another,
and constructs `sync`'s and `media`'s adapters of CPE's two ports to hand them to CPE, and `media`'s adapter of
DaTEI's files port and DPE's answer to its name port to hand them to DaTEI.

## `validate`: DPE's data, then CPE's projects, strictly

`access-server validate <data_dir>` (`validate.rs`) runs `dpe_server::validate` on DPE's data directory, then
`cpe_server::validate` over the same CPE configuration and ports `serve` uses (`serve::cpe_setup_from_env`:
`CPE_*`, `SYNC_DATA_DIR`, `MEDIA_DATA_DIR`; no variable of its own), whether or not `CPE_BASE` is set. It
prints every CPE project's outcome before it exits, and exits non-zero when DPE fails, any CPE project fails,
or it finds no project folder; a project with no Ready token is a printed warning. `--inputs <dir>` adds the
data-free check of what a directory laid out as the VRE bridge's shipped inputs holds for each project's
shortcode, and fails the run when the directory is not there; a project with neither stand-in data nor
shipped inputs gets a printed note. `--must-serve <shortcode>` fails the run when that project is unknown,
failed or in no folder: `just validate-cpe` passes 0803, so a deleted fixture cannot pass as an unknown
project. The strictness is the verb's alone: `serve` has no strict start and keeps taking only a failing
project offline.

## Router assembly: the traced/untraced order matters

`serve.rs`'s `app()` merges DPE's router and nests CPE's and DaTEI's, and `assemble()` applies the compression,
OTel and baseline-header layers, then mounts `/healthz`, `/version` and `POST /telemetry/collect` *after* `.layer()`. Axum does not wrap routes declared
after a `.layer()` call, so this order is what keeps liveness probes, version checks and the telemetry beacon
itself untraced. A test pins it — do not reorder without checking `serve.rs`'s tests.

`/version` answers `access_version::VERSION` as plain text with `Cache-Control: no-store`. The value lives in
`version/`, a library of its own, because it is stamped (`ACCESS_VERSION` under `--stamp`, `dev` otherwise) and
the binary must stay unstamped (`docs/src/bazel.md`, *Version stamping*).

The baseline headers sit with the OTel layers, so the same order keeps them off those three routes:
`X-Content-Type-Options: nosniff` and `Content-Security-Policy: base-uri 'self'; object-src 'none'`, each
added with `SetResponseHeaderLayer::if_not_present`. An answer that sets its own keeps it: CPE's SVGs carry a
script-blocking policy, and its static files their own `nosniff`, sent once. A directive that restricts
scripts, styles, images or connections (an enforcing or report-only page policy) is not added here until
the owner decides where reports go (`docs/src/dpe/operations.md`, *Response Headers*).

The compression layer (tower-http's `CompressionLayer`, gzip and brotli) is the innermost: the one place the
Access Area compresses, so no capability compresses its own answers. Fonts (`font/*`), images, server-sent
events and bodies under 32 bytes are left out, and so are the three untraced routes.

## CPE: nested at its base, activated in the background

- **The base has one source.** `mount_cpe` nests `Cpe::router()` at `Cpe::base()` (`CPE_BASE`), and CPE
  writes the same value in front of every link. This crate writes no CPE path of its own; a test fails
  on a `"/cpe` literal in a file of `src/` outside a test module.
- **Nested, never merged.** CPE's router ends in its own fallback, so every path under the base is
  CPE's (its 404 and its 503 included) and every other path stays DPE's, `ServeDir` fallback included.
  Axum panics on merging two routers that each have a fallback. `nest` does not match `<base>/`, so
  that one path has its own route. `<base>` and `<base>/` are both the root of CPE's router, which is
  CPE's overview of its projects; neither redirects to the other.
- **No base, no mount.** With `CPE_BASE` unset or refused, `Cpe::base()` is empty: `nest` panics on an
  empty path and CPE at the root would answer DPE's paths, so the binary serves DPE alone and logs why.
  `just run`, `just dev` and the Docker image set `CPE_BASE=/cpe`. The image also sets `CPE_PROJECTS_DIR` to
  the copy it carries; `CPE_PUBLIC_ORIGIN`, `SYNC_DATA_DIR` and `MEDIA_DATA_DIR` are the deployment's to set,
  the last two to the locations the VRE bridge writes, mounted read-only.
- **CPE never stops or delays DPE.** `CpeConfig::load` and `Cpe::new` cannot fail and read nothing.
  `activate_in_background` calls `Cpe::follow` in `spawn_blocking` after the listener is bound, over `sync-store`'s
  `LiveArchiveProjection` on `SYNC_DATA_DIR` (default `areas/access/sync/data`) and `media-store`'s
  `LiveDepositedFiles` on `MEDIA_DATA_DIR` (default `areas/access/media/data`); `data_dir` takes an empty value
  for unset. Until the first activation finishes, and for a project that failed, CPE answers 503; a missing data directory is
  such a failure, not a start-up error, and a missing `MEDIA_DATA_DIR` is logged as a warning. Do not `.await` the activation and do not `expect` anything of CPE's in `serve()`.
  `serve()` passes `SYNC_POLL_SECS` (`poll_interval`, which takes the variable's name and default) to
  `LiveArchiveProjection::with_poll_interval`, and
  `RETRY_AFTER_POLLS` poll intervals to `follow` as the wait before it retries a held-back re-activation; CPE re-activates on
  `sync`'s announcements on a thread of its own (`docs/src/cpe/operations.md`, *Refresh*). The Ready-token poll
  belongs to `sync` and `media`, so add no reload endpoint or signal for CPE here (ADR-0012). CPE's bytes port has no
  subscription, so CPE hears `sync` alone. Not yet in code: CPE re-activates every project instead of rebuilding
  the one named (DEV-7989).
  `app` tries CPE's mount inside its own `catch_unwind` (`try_mount`, as DaTEI's below): if that build panics,
  it logs an error naming `CPE_BASE` and serves the others without CPE. No base does that today: a route of DPE's or the binary's under the base
  (`/healthz`, `/dpe/projects`) keeps answering, and only a second any-method route for `<base>/` panics.
- **Hidden projects are the root's to read.** `hidden_projects_from_env` reads `ACCESS_HIDDEN_PROJECTS` once
  (`parse_hidden_projects`: trimmed, upper-cased, checked with `cpe_ports::is_shortcode`; a bad entry is a
  warning, never a stop) and hands the set to each capability that presents projects as a value in its
  config, `CpeConfig::hidden_shortcodes` and DaTEI's `DateiConfig`; no capability reads the variable itself. The image does not
  set it: it is the deployment's to set, as `CPE_PUBLIC_ORIGIN` is (`areas/access/CONTEXT.md`, Hidden project).
- **The span of a CPE request.** The OTel layer sees CPE as one service, so `name_span_by_cpe_route`
  names the span from the `cpe_server::MatchedRoute` CPE puts on its responses:
  `GET /cpe/<project id>/<route template>`, and `GET /cpe/` for the overview. A path that matches no
  route keeps the method alone.

## DaTEI: nested at its base, activated after CPE

- **The base has one source.** `DATEI_BASE` (`DateiConfig::from_env`, with `DATEI_READ_MODEL_DIR`); DaTEI writes
  the same value in front of every link. `datei_config` leaves DaTEI unmounted, logged, when the base is unset
  or empty, the configuration is refused, or the base is `/dpe`, `/healthz`, `/version`, `/telemetry`, `/ark:` or CPE's base,
  or a path under one. The `"/cpe` literal test refuses `"/datei` too.
- **Nested like CPE.** `mount` serves both: DaTEI's router ends in its own fallback, so every path under the base
  is DaTEI's (its 404, its 503, the project gate and `X-Robots-Tag` included). `<base>/` has the explicit
  route into its root, where DaTEI answers it as any unmatched path: DaTEI has no overview. DaTEI's pages are routes, so the OTel layer names their spans by the route template
  (`GET /datei/{project}/{view}`) without CPE's response-extension workaround; an unmatched path keeps the
  method alone.
- **Each mount on its own.** `app()` tries CPE's and DaTEI's mounts each in its own `catch_unwind` on a clone of
  the router before it, building the whole app once over the mount (`try_mount`); a panic is logged naming the
  variable, and the others stay mounted.
- **DaTEI never stops or delays DPE or CPE.** After the bind, `activate_datei_in_background` waits on the
  `JoinHandle` of CPE's first activation (none when CPE is not mounted; a panic releases it too), then runs
  `Datei::activate` on the blocking pool over `media_store::LiveDateiFiles` on `MEDIA_DATA_DIR` and
  `Dpe::project_names()`, the adapter polling `MEDIA_DATA_DIR`'s Ready tokens every `MEDIA_POLL_SECS`
  (`poll_interval`, default `media_store::DEFAULT_POLL_INTERVAL`) once subscribed. `activate` subscribes, builds every
  project, then follows `media`'s announcements on the same task until DaTEI's cancellation flag is set (or the
  adapter drops its listener); `serve()` hands `DateiConfig::from_env` `RETRY_AFTER_POLLS` poll intervals as its
  retry delay, and `docs/src/datei/operations.md` holds the follow's rules. The graceful-shutdown
  future sets the flag as the signal arrives, and `serve()` sets it again from a drop guard (`ShutdownOnDrop`) however
  it ends; the runtime waits for the blocking task at exit, so `serve()` must never end without the flag set. Operations: `docs/src/datei/operations.md`.
- **The hidden set** is handed to DaTEI as `BTreeSet<datei_ports::Shortcode>`, from the same
  `ACCESS_HIDDEN_PROJECTS` read.
- **Tests and the local recipe.** `//areas/access/server/testing:datei_bridge_fixture` (`testonly`, a package of its own:
  only it is granted `shared_stand_in`) lays a DaTEI project out as the
  VRE bridge writes it; `just datei-fixture` serves the reproduction fixture that way.

## The image: the places that have to agree

The published image is `:image` in `BUILD.bazel`. `image_data` maps each data directory to its place in the
image, and the `env` of `app_image` names where each copy is. Today that is `server/data` (`DPE_DATA_DIR`) and
`cpe/projects` (`CPE_PROJECTS_DIR`), each under `/app/`. Data for a capability is added in both, as a
filegroup the data's package grants to this one, and in the environment table of `docs/src/dpe/operations.md`.
Nothing checks that they agree: a directory the layer places where no `env` points, or an `env` that names the
wrong place, builds, and the container is healthy with CPE answering 503, or an overview with no project and
its not-found. `just image-smoke` starts the image and expects `/healthz` to answer, which a misplaced data
directory still passes.

The image carries no data of `sync`'s or `media`'s, and sets neither `SYNC_DATA_DIR` nor `MEDIA_DATA_DIR`:
a deployment mounts the VRE bridge's locations (`areas/deposit/ADR-0005`). Their committed `data` filegroups
are `testonly`, so `image_data`, which is not, fails analysis if it lists one; keep them `testonly` and do
not add a non-`testonly` copy. With neither variable set, the image serves DPE and no CPE project.

The PR preview deploys `:image_preview` instead: `:image`'s env and tars (`_IMAGE_ENV`, `_IMAGE_TARS`) plus the
`testonly` layer `image_preview_data`, which places both fixtures under `/app/preview/`, and the two variables
naming them. It is `testonly`, so the fixtures stay out of every release image; `app_image` and `files_layer`
pass `testonly` to each target they create. `just image-smoke` expects 200 from its `/cpe/incunabula`, which
fails if the layer and the variables disagree. A change to `:image`'s env or tars goes into the two lists, so
the preview stays the release image plus the fixture.

A new capability's paths also go into each path filter that should see it (`a11y-dpe.yml`,
`cloud-run-dpe-pull-request.yml`, `scout-dpe.yml`); `docs/src/deployment.md` says what each runs on. All three
have `areas/access/cpe/**`, `areas/access/sync/**` and `areas/access/media/**` beside DPE's and this crate's
paths, so a change to a presentation's files is previewed, scanned and checked for accessibility.
`a11y-cpe.yml`, which runs CPE's suite (`areas/access/cpe/web-e2e-tests`, `just test-e2e-cpe`), filters on
`areas/access/**` as a whole, so a new capability of the Access Area is already in it.
`bazel query 'deps(//areas/access/server:image_musl)' --output=package` lists every package the image is
built from.

## Dependency boundary

`BUILD.bazel` depends on `dpe-server`, `cpe-server`, `cpe-ports`, `datei-server`, `datei-ports`, `sync-store`,
`media-store`, `shared-rate-limit`, `shared-telemetry` and infra crates only — never on a capability's `core`, `web` or `api-*` crate, and never on
`cpe-store`. This crate imports only `dpe-server`'s public surface (`DpeConfig`, `Dpe` with `project_names`, `validate`,
`normalize_page_url`), `datei-server`'s (`Datei`, `DateiConfig`), `datei-ports`' traits and `Shortcode`,
`cpe-server`'s (`CpeConfig`, `Cpe`,
`MatchedRoute`, `validate` and its `Validation`, `ProjectOutcome` and `InputsCheck`), the ports' traits and `is_shortcode` from `cpe-ports`, `sync-store`'s `LiveArchiveProjection` and
`DEFAULT_POLL_INTERVAL`, and `media-store`'s `LiveDepositedFiles`, `LiveDateiFiles` and `DEFAULT_POLL_INTERVAL`;
reaching past them into a capability's internals defeats the boundary the capability crate exists
to hold. Bazel `visibility` enforces this: no `core`, `web` or `api-*` target and not `cpe-store` grants this
package, so such an edge fails analysis (ADR-0003, ADR-0007).

## Telemetry identity is DPE's, not this crate's

The OTel tracer name and the Pyroscope application name are pinned to the literal `"dpe-server"`
(`observability.rs::TELEMETRY_NAME`), and the telemetry collector's OTel scope and the Pyroscope
`service.namespace` tag are `"dpe"`. These are Grafana dashboard identities, not derived from
`CARGO_PKG_NAME`: renaming this crate must never change what a dashboard groups traces and
profiles under. CPE's requests are traced by the same layers and so appear under this identity
too, told apart by their span names; CPE sends no browser beacons. If CPE gets a telemetry identity
of its own, it keeps it the same way — this constant does not become a general one.
